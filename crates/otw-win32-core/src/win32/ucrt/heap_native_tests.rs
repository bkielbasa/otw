//! `malloc`, `free` and `calloc` as a program runs them (#3028): OTW's
//! machine code on an emulated processor, with the heap's pool answering
//! the calls it goes on to, checked against a plain list of the blocks a
//! program has.

use super::{CALLOC_X64, FREE_X64, MALLOC_X64};
use crate::kernel::syscall::{placed, Native};
use crate::win32::{GuestHeap, PoolMemory, PoolState, Pooled, POOL_CAP, POOL_SMALL_MAX, POOL_TEB_CACHE};
use std::collections::BTreeMap;
use unicorn_engine::{
    unicorn_const::{Arch, Mode},
    Prot, RegisterX86 as Reg, Unicorn,
};

const CODE: u64 = 0x10000;
const THUNK: u64 = 0x18000;
const RETURN: u64 = 0x18800;
const TEBS: u64 = 0x30000;
const STACK: u64 = 0x60000;
/// The heap's first megabytes (`HEAP_BASE`), all a test uses.
const HEAP: u64 = 0x0080_0000;
const HEAP_MAPPED: u64 = 0x0080_0000;
const TABLES: u64 = 0x4000_0000;
const THREADS: usize = 4;

struct Memory<'a> {
    uc: &'a mut Unicorn<'static, ()>,
    tables: &'a mut u64,
}

impl PoolMemory for Memory<'_> {
    fn read(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.uc.mem_read_as_vec(u64::from(va), len).ok()
    }
    fn write(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.uc.mem_write(u64::from(va), bytes).ok()
    }
    fn can_map(&self) -> bool {
        true
    }
    fn map(&mut self, size: u32) -> Option<u32> {
        let at = TABLES + *self.tables;
        self.uc.mem_map(at, size as u64, Prot::ALL).ok()?;
        *self.tables += u64::from(size);
        Some(at as u32)
    }
}

/// How a call went.
#[derive(Debug, PartialEq, Clone, Copy)]
enum Ran {
    Returned(u64),
    SystemCall,
}

struct Machine {
    uc: Unicorn<'static, ()>,
    heap: GuestHeap,
    tables: u64,
    /// Calls the code finished itself, and calls it went on with.
    alone: u32,
    calls: u32,
}

const MALLOC: u64 = CODE;
const FREE: u64 = CODE + 0x100;
const CALLOC: u64 = CODE + 0x200;

impl Machine {
    fn new() -> Self {
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        for (base, size) in [(CODE, 0x10000), (TEBS, 0x3000 * THREADS as u64), (STACK, 0x1000), (HEAP, HEAP_MAPPED)] {
            uc.mem_map(base, size, Prot::ALL).unwrap();
        }
        let codes: [(u64, &'static [u8]); 3] = [(MALLOC, &MALLOC_X64), (FREE, &FREE_X64), (CALLOC, &CALLOC_X64)];
        for (at, code) in codes {
            uc.mem_write(at, &placed(Native { code, slow: true }, at, THUNK)).unwrap();
        }
        uc.mem_write(THUNK, &[0xF4]).unwrap();
        uc.mem_write(RETURN, &[0xF4]).unwrap();
        Machine { uc, heap: GuestHeap::default(), tables: 0, alone: 0, calls: 0 }
    }

    fn teb(thread: usize) -> u32 {
        (TEBS + 0x3000 * thread as u64) as u32
    }

    fn memory(&mut self) -> (Memory<'_>, &GuestHeap) {
        (Memory { uc: &mut self.uc, tables: &mut self.tables }, &self.heap)
    }

    /// Runs the code at `at` on `thread` to its return or its system
    /// call, which finds the arguments as they came.
    fn run(&mut self, thread: usize, at: u64, args: [u64; 2]) -> Ran {
        let sp = STACK + 0x800;
        self.uc.mem_write(sp, &RETURN.to_le_bytes()).unwrap();
        for (reg, value) in [(Reg::GS_BASE, u64::from(Self::teb(thread))), (Reg::RSP, sp), (Reg::RCX, args[0]), (Reg::RDX, args[1])] {
            self.uc.reg_write(reg, value).unwrap();
        }
        let _ = self.uc.emu_start(at, 0, 0, 10_000);
        let rip = self.uc.reg_read(Reg::RIP).unwrap();
        if rip == THUNK || rip == THUNK + 1 {
            assert_eq!(self.uc.reg_read(Reg::RSP).unwrap(), sp, "the system call sees the caller's stack");
            assert_eq!(self.uc.reg_read(Reg::RCX).unwrap(), args[0], "and its first argument");
            if at == CALLOC {
                assert_eq!(self.uc.reg_read(Reg::RDX).unwrap(), args[1], "and its second");
            }
            self.calls += 1;
            return Ran::SystemCall;
        }
        assert!(rip == RETURN || rip == RETURN + 1, "the code at {at:#x} stopped at {rip:#x}");
        assert_eq!(self.uc.reg_read(Reg::RSP).unwrap(), sp + 8);
        self.alone += 1;
        Ran::Returned(self.uc.reg_read(Reg::RAX).unwrap())
    }

    /// The call `malloc`'s code goes on to (`ucrt::small_or_grow`).
    fn malloc_call(&mut self, thread: usize, size: u64) -> u32 {
        let (mut memory, heap) = self.memory();
        let pooled = u32::try_from(size).map_or(Pooled::Unavailable, |size| heap.pool_alloc(&mut memory, thread as u32 + 1, Self::teb(thread), size));
        match pooled {
            Pooled::Block(block) => block,
            Pooled::Unavailable => heap.alloc(size as u32).unwrap_or(0),
            Pooled::Refused => panic!("all the memory is there"),
        }
    }

    fn malloc(&mut self, thread: usize, size: u64) -> u32 {
        match self.run(thread, MALLOC, [size, 0]) {
            Ran::Returned(block) => block as u32,
            Ran::SystemCall => self.malloc_call(thread, size),
        }
    }

    fn calloc(&mut self, thread: usize, count: u64, size: u64) -> u32 {
        match self.run(thread, CALLOC, [count, size]) {
            Ran::Returned(block) => block as u32,
            Ran::SystemCall => {
                let Some(bytes) = count.checked_mul(size) else { return 0 };
                let block = self.malloc_call(thread, bytes);
                self.uc.mem_write(u64::from(block), &vec![0; bytes as usize]).unwrap();
                block
            }
        }
    }

    /// `free`: whether a block was freed (the call's own answer; the code
    /// alone frees only what the program has).
    fn free(&mut self, thread: usize, block: u64) -> bool {
        match self.run(thread, FREE, [block, 0]) {
            Ran::Returned(_) => true,
            Ran::SystemCall => {
                let Ok(block) = u32::try_from(block) else { return false };
                let (mut memory, heap) = self.memory();
                match heap.pool_free(&mut memory, thread as u32 + 1, block) {
                    PoolState::NotPooled => heap.free(block),
                    PoolState::InUse(_) => true,
                    PoolState::NotInUse => false,
                    PoolState::Refused => panic!("all the memory is there"),
                }
            }
        }
    }

    /// `_msize` (`crt_pool::size_of`).
    fn size_of(&mut self, block: u32) -> Option<u32> {
        let (mut memory, heap) = self.memory();
        match heap.pool_state(&mut memory, block) {
            PoolState::NotPooled => heap.size_of(block),
            PoolState::InUse(size) => Some(size),
            _ => None,
        }
    }

    fn settle(&mut self, block: u32) -> PoolState {
        let (mut memory, heap) = self.memory();
        heap.pool_settle(&mut memory, block)
    }

    fn thread_ends(&mut self, thread: usize) {
        let (mut memory, heap) = self.memory();
        heap.pool_thread_ended(&mut memory, thread as u32 + 1, Some(Self::teb(thread)));
    }

    fn fill(&mut self, block: u32, size: u32, tag: u8) {
        self.uc.mem_write(u64::from(block), &vec![tag; size as usize]).unwrap();
    }

    fn bytes(&mut self, block: u32, size: u32) -> Vec<u8> {
        self.uc.mem_read_as_vec(u64::from(block), size as usize).unwrap()
    }
}

/// Numbers from a seed (xorshift): the same run every time.
struct Numbers(u64);

impl Numbers {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// The blocks a program has: address to size and the byte it is filled
/// with.
#[derive(Default)]
struct Model {
    live: BTreeMap<u32, (u32, u8)>,
    tag: u8,
}

impl Model {
    /// A new block: aligned, apart from every other, of the size asked.
    fn add(&mut self, machine: &mut Machine, block: u32, size: u32) {
        assert_ne!(block, 0, "no block of {size} bytes");
        assert_eq!(block % 16, 0, "{block:#x} is aligned to 16 bytes");
        let extent = size.max(1).next_multiple_of(16);
        if let Some((&before, &(length, _))) = self.live.range(..=block).next_back() {
            assert!(before + length.max(1).next_multiple_of(16) <= block, "{block:#x} lies in the block at {before:#x}");
        }
        if let Some((&after, _)) = self.live.range(block..).next() {
            assert!(block + extent <= after, "{block:#x} of {size} bytes reaches the block at {after:#x}");
        }
        assert_eq!(machine.size_of(block), Some(size), "the size of {block:#x}");
        self.tag = self.tag.wrapping_add(1).max(1);
        machine.fill(block, size, self.tag);
        self.live.insert(block, (size, self.tag));
    }

    /// A block the program has still holds what it wrote.
    fn check(&self, machine: &mut Machine, block: u32) {
        let (size, tag) = self.live[&block];
        assert!(machine.bytes(block, size).iter().all(|&b| b == tag), "{block:#x} was written over");
        assert_eq!(machine.size_of(block), Some(size));
    }

    fn any(&self, numbers: &mut Numbers) -> Option<u32> {
        let index = numbers.below(self.live.len().max(1) as u64) as usize;
        self.live.keys().nth(index).copied()
    }
}

fn size(numbers: &mut Numbers) -> u32 {
    match numbers.below(20) {
        0 => 0,
        1 => 513 + numbers.below(4000) as u32,
        2..=4 => 1 + numbers.below(u64::from(POOL_SMALL_MAX)) as u32,
        5..=8 => [16, 64, 256, 512][numbers.below(4) as usize],
        _ => 1 + numbers.below(96) as u32,
    }
}

/// A program's threads allocate, free each other's blocks, free twice,
/// free what is no block, end and start again: every block is where no
/// other is, keeps its bytes and its size, and at the end the heap has
/// nothing left.
fn random_run(seed: u64, steps: u32) {
    let mut machine = Machine::new();
    let mut model = Model::default();
    let mut numbers = Numbers(seed);
    let mut freed: Vec<u32> = Vec::new();
    for _ in 0..steps {
        let thread = numbers.below(THREADS as u64) as usize;
        match numbers.below(100) {
            0..=41 => {
                let size = size(&mut numbers);
                let block = machine.malloc(thread, u64::from(size));
                model.add(&mut machine, block, size);
            }
            42..=45 => {
                let (count, each) = (1 + numbers.below(8), 1 + numbers.below(80));
                let block = machine.calloc(thread, count, each);
                let bytes = (count * each) as u32;
                assert!(machine.bytes(block, bytes).iter().all(|&b| b == 0), "calloc's block is zeroed");
                model.add(&mut machine, block, bytes);
            }
            46..=85 => {
                let Some(block) = model.any(&mut numbers) else { continue };
                model.check(&mut machine, block);
                assert!(machine.free(thread, u64::from(block)), "{block:#x} is a block");
                model.live.remove(&block);
                freed.push(block);
            }
            // A block freed already (and not given out again since), a
            // pointer into a block, one above 4 GiB: nothing happens.
            86..=89 => {
                let Some(&block) = freed.get(numbers.below(freed.len().max(1) as u64) as usize) else { continue };
                if !model.live.contains_key(&block) && machine.size_of(block).is_none() {
                    assert!(!machine.free(thread, u64::from(block)), "{block:#x} was freed already");
                }
            }
            90 => {
                let Some(block) = model.any(&mut numbers) else { continue };
                assert!(!machine.free(thread, u64::from(block) + 8) || !model.live.contains_key(&(block + 8)));
                assert!(!machine.free(thread, u64::from(block) | 1 << 32));
                model.check(&mut machine, block);
            }
            // `realloc` where it is: the block is one like any other.
            91..=93 => {
                let Some(block) = model.any(&mut numbers) else { continue };
                let (size, tag) = model.live[&block];
                assert!(matches!(machine.settle(block), PoolState::NotPooled | PoolState::InUse(_)));
                assert_eq!(machine.heap.size_of(block), Some(size));
                let smaller = size / 2;
                assert!(machine.heap.resize_in_place(block, smaller));
                model.live.insert(block, (smaller, tag));
            }
            // Freed by a part of OTW that has no memory to look at.
            94..=95 => {
                let Some(block) = model.any(&mut numbers) else { continue };
                assert!(machine.heap.free(block));
                model.live.remove(&block);
                freed.push(block);
            }
            _ => machine.thread_ends(thread),
        }
        // What the threads keep is bounded.
        let most = model.live.len() + THREADS * (POOL_SMALL_MAX as usize / 16) * POOL_CAP as usize + 64;
        assert!(machine.heap.pool_blocks() <= most);
    }
    let live: Vec<u32> = model.live.keys().copied().collect();
    for (index, block) in live.into_iter().enumerate() {
        model.check(&mut machine, block);
        assert!(machine.free(index % THREADS, u64::from(block)));
    }
    for thread in 0..THREADS {
        machine.thread_ends(thread);
    }
    // (A block freed without memory waits for a call that has some.)
    machine.malloc_call(0, 16);
    machine.thread_ends(0);
    assert_eq!(machine.heap.pool_blocks(), 1, "the one block of the last call");
    // The directory of the tables, and that block.
    assert_eq!(machine.heap.blocks().len(), 2, "{:x?}", machine.heap.blocks());
}

#[test]
fn threads_allocate_and_free_as_a_plain_list_of_blocks_says() {
    for seed in [0x3028, 0x9E37_79B9_7F4A_7C15, 77] {
        random_run(seed, 4000);
    }
}

#[test]
fn a_block_of_a_size_asked_for_before_needs_no_call() {
    let mut machine = Machine::new();
    for size in [1u64, 16, 17, 64, 256, 512] {
        let first = machine.malloc(0, size);
        assert!(machine.free(0, u64::from(first)));
        let calls = machine.calls;
        for _ in 0..200 {
            let block = machine.malloc(0, size);
            assert_eq!(block, first, "the block freed last");
            assert_eq!(machine.size_of(block), Some(size as u32));
            assert!(machine.free(0, u64::from(block)));
        }
        assert_eq!(machine.calls, calls, "{size} bytes");
    }
    // A size of 0 and one over the most are the call's.
    for size in [0, u64::from(POOL_SMALL_MAX) + 1, 1 << 40] {
        assert_eq!(machine.run(0, MALLOC, [size, 0]), Ran::SystemCall);
    }
}

#[test]
fn many_blocks_cost_a_call_for_several() {
    let mut machine = Machine::new();
    let blocks: Vec<u32> = (0..1000).map(|_| machine.malloc(0, 48)).collect();
    assert!(machine.calls <= 1000 / 16 + 4, "{} calls for 1000 blocks", machine.calls);
    // Freed by another thread: a call for each half list it gives back.
    let before = machine.calls;
    machine.malloc(1, 48);
    for block in blocks {
        assert!(machine.free(1, u64::from(block)));
    }
    assert!(machine.calls - before <= 1000 / 15 + 4, "{} calls to free 1000 blocks", machine.calls - before);
    // What the second thread keeps is no more than a list.
    assert!(machine.heap.pool_blocks() <= 2 * POOL_CAP as usize + 1);
}

#[test]
fn what_is_no_block_of_the_programs_is_the_calls() {
    let mut machine = Machine::new();
    assert!(matches!(machine.run(0, FREE, [0, 0]), Ran::Returned(_)), "free(NULL) is done");
    let block = u64::from(machine.malloc(0, 40));
    let other = u64::from(machine.heap.alloc(40).unwrap());
    // No list yet in the second thread; not aligned; above 4 GiB; a block
    // that is not the pool's; one freed already.
    assert_eq!(machine.run(1, FREE, [block, 0]), Ran::SystemCall);
    for pointer in [block + 8, block | 1 << 32, other, 0x1234_5670] {
        assert_eq!(machine.run(0, FREE, [pointer, 0]), Ran::SystemCall, "{pointer:#x}");
    }
    assert!(machine.free(0, block));
    assert_eq!(machine.run(0, FREE, [block, 0]), Ran::SystemCall, "freed twice");
    assert!(!machine.free(0, block));
    // It is given out once.
    let again = machine.malloc(0, 40);
    assert_eq!(u64::from(again), block);
    assert_ne!(machine.malloc(0, 40), again);
}

#[test]
fn calloc_zeroes_a_block_used_before() {
    let mut machine = Machine::new();
    let block = machine.malloc(0, 100);
    machine.fill(block, 112, 0xEE);
    assert!(machine.free(0, u64::from(block)));
    let calls = machine.calls;
    let zeroed = machine.calloc(0, 25, 4);
    assert_eq!((zeroed, machine.calls), (block, calls), "from the list, without a call");
    assert!(machine.bytes(zeroed, 112).iter().all(|&b| b == 0));
    assert_eq!(machine.size_of(zeroed), Some(100));
    // A product that does not fit, and one of 0, are the call's, with
    // both arguments as they came.
    assert_eq!(machine.run(0, CALLOC, [u64::MAX / 2, 4]), Ran::SystemCall);
    assert_eq!(machine.run(0, CALLOC, [0, 4]), Ran::SystemCall);
}

#[test]
fn a_thread_that_ends_gives_its_blocks_back() {
    let mut machine = Machine::new();
    let blocks: Vec<u32> = (0..40).map(|_| machine.malloc(2, 200)).collect();
    for block in blocks {
        assert!(machine.free(2, u64::from(block)));
    }
    assert!(machine.heap.pool_blocks() > 0);
    machine.thread_ends(2);
    assert_eq!(machine.heap.pool_blocks(), 0);
    assert_eq!(machine.uc.mem_read_as_vec(u64::from(Machine::teb(2) + POOL_TEB_CACHE), 4).unwrap(), [0; 4]);
    assert_eq!(machine.heap.blocks().len(), 1, "the directory of the tables alone");
    // A thread with its number starts with new lists.
    let block = machine.malloc(2, 200);
    assert_eq!(machine.size_of(block), Some(200));
}
