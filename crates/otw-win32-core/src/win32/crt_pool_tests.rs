//! The pool's blocks as the heap's functions see them (#3028): a block
//! `malloc` gave a 64-bit program is one of the process heap's, for the
//! C runtime's and KERNEL32's functions alike.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{x64, Sparse};
use crate::win32::{lockless, ApiContext, POOL_TEB_CACHE};

/// A 64-bit program's memory that can make new memory (the tables), the
/// thread running in it chosen.
struct Program {
    memory: Sparse,
    thread: u32,
    mapped: u32,
    can_map: bool,
}

impl GuestMemory for Program {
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
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn map_region(&mut self, _preferred: u32, size: u32) -> Option<u32> {
        if !self.can_map {
            return None;
        }
        self.mapped += size;
        Some(0x4000_0000 + self.mapped - size)
    }
}

/// The same memory for a call answered without the process's lock.
impl lockless::Memory for Program {
    fn read(&mut self, _va: u64, _len: usize) -> Option<Vec<u8>> {
        None
    }
    fn write(&mut self, _va: u64, _bytes: &[u8]) -> Option<()> {
        None
    }
    fn read_present(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va as u32, len)
    }
    fn write_present(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va as u32, bytes)
    }
}

const HEAP: &str = "api-ms-win-crt-heap-l1-1-0.dll";
const KERNEL: &str = "KERNEL32.dll";

fn program() -> (ApiContext, Program) {
    let (ctx, memory) = x64();
    (ctx, Program { memory, thread: 1, mapped: 0, can_map: true })
}

fn call(ctx: &ApiContext, memory: &mut Program, dll: &str, name: &str, args: &[u64]) -> u64 {
    let import = ImportName::ByName(name.into());
    let args = Args::from_wide(args, true);
    let outcome = SystemCalls::call(ctx, memory, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn pooled(ctx: &ApiContext) -> usize {
    ctx.shared.borrow().heap.pool_blocks()
}

#[test]
fn a_small_block_is_the_pools_and_the_heaps_functions_know_it() {
    let (ctx, mut memory) = program();
    let block = call(&ctx, &mut memory, HEAP, "malloc", &[42]);
    assert_ne!(block, 0);
    assert_eq!(block % 16, 0);
    assert!(pooled(&ctx) >= 1);
    // The thread's TEB names its lists.
    assert_ne!(memory.read_u32(memory.current_tib() + POOL_TEB_CACHE), Some(0));
    // The size asked for, not the 48 bytes it takes.
    assert_eq!(call(&ctx, &mut memory, HEAP, "_msize", &[block]), 42);
    assert_eq!(call(&ctx, &mut memory, KERNEL, "HeapSize", &[1, 0, block]), 42);
    assert_eq!(call(&ctx, &mut memory, KERNEL, "HeapValidate", &[1, 0, block]), 1);
    // HeapFree frees it; after that it is no block, and a second HeapFree
    // and a second free do nothing.
    assert_eq!(call(&ctx, &mut memory, KERNEL, "HeapFree", &[1, 0, block]), 1);
    assert_eq!(call(&ctx, &mut memory, KERNEL, "HeapValidate", &[1, 0, block]), 0);
    assert_eq!(call(&ctx, &mut memory, HEAP, "_msize", &[block]), u64::MAX);
    assert_eq!(call(&ctx, &mut memory, KERNEL, "HeapSize", &[1, 0, block]) as u32, u32::MAX);
    call(&ctx, &mut memory, KERNEL, "HeapFree", &[1, 0, block]);
    call(&ctx, &mut memory, HEAP, "free", &[block]);
    // The next block of the size is that one, once.
    assert_eq!(call(&ctx, &mut memory, HEAP, "malloc", &[40]), block);
    assert_ne!(call(&ctx, &mut memory, HEAP, "malloc", &[40]), block);
    // A block of 0 bytes, a big one and HeapAlloc's are the heap's own.
    let before = pooled(&ctx);
    for size in [0, 513, 4096] {
        let other = call(&ctx, &mut memory, HEAP, "malloc", &[size]);
        assert_eq!(call(&ctx, &mut memory, HEAP, "_msize", &[other]), size);
        call(&ctx, &mut memory, HEAP, "free", &[other]);
    }
    let other = call(&ctx, &mut memory, KERNEL, "HeapAlloc", &[1, 0, 42]);
    call(&ctx, &mut memory, HEAP, "free", &[other]);
    assert_eq!(pooled(&ctx), before);
    assert_eq!(call(&ctx, &mut memory, KERNEL, "HeapValidate", &[1, 0, other]), 0);
}

#[test]
fn a_block_changed_where_it_is_keeps_its_bytes() {
    let (ctx, mut memory) = program();
    let text: Vec<u8> = (1..=40).collect();
    // realloc: in place while it fits in the 48 bytes, then moved.
    let block = call(&ctx, &mut memory, HEAP, "malloc", &[40]);
    memory.write_bytes(block as u32, &text).unwrap();
    assert_eq!(call(&ctx, &mut memory, HEAP, "realloc", &[block, 48]), block);
    assert_eq!(call(&ctx, &mut memory, HEAP, "_msize", &[block]), 48);
    let moved = call(&ctx, &mut memory, HEAP, "realloc", &[block, 300]);
    assert_ne!(moved, block);
    assert_eq!(memory.read_bytes(moved as u32, 40), Some(text.clone()));
    assert_eq!(call(&ctx, &mut memory, HEAP, "_msize", &[moved]), 300);
    assert_eq!(call(&ctx, &mut memory, HEAP, "_msize", &[block]), u64::MAX, "the old block is freed");
    // HeapReAlloc and _expand of one `malloc` gave.
    let block = call(&ctx, &mut memory, HEAP, "malloc", &[100]);
    memory.write_bytes(block as u32, &text).unwrap();
    assert_eq!(call(&ctx, &mut memory, HEAP, "_expand", &[block, 110]), block);
    assert_eq!(call(&ctx, &mut memory, KERNEL, "HeapSize", &[1, 0, block]), 110);
    let moved = call(&ctx, &mut memory, KERNEL, "HeapReAlloc", &[1, 0, block, 5000]);
    assert_eq!(memory.read_bytes(moved as u32, 40), Some(text));
    assert_eq!(call(&ctx, &mut memory, KERNEL, "HeapSize", &[1, 0, moved]), 5000);
    // realloc(block, 0) frees; LocalFree of a block `malloc` gave too.
    let block = call(&ctx, &mut memory, HEAP, "malloc", &[24]);
    assert_eq!(call(&ctx, &mut memory, HEAP, "realloc", &[block, 0]), 0);
    assert_eq!(call(&ctx, &mut memory, HEAP, "_msize", &[block]), u64::MAX);
    let block = call(&ctx, &mut memory, HEAP, "malloc", &[24]);
    assert_eq!(call(&ctx, &mut memory, KERNEL, "LocalFree", &[block]), 0);
    assert_eq!(call(&ctx, &mut memory, KERNEL, "HeapValidate", &[1, 0, block]), 0);
}

#[test]
fn a_thread_that_ends_gives_back_what_it_kept() {
    let (ctx, mut memory) = program();
    memory.thread = 7;
    let blocks: Vec<u64> = (0..20).map(|_| call(&ctx, &mut memory, HEAP, "malloc", &[64])).collect();
    // Freed by another thread (which has no lists: they are the heap's
    // again); the first still keeps what it was given ahead.
    memory.thread = 8;
    for &block in &blocks {
        call(&ctx, &mut memory, HEAP, "free", &[block]);
    }
    assert!(pooled(&ctx) > 0);
    for thread in [7, 8] {
        SystemCalls::thread_exited(&ctx, &mut memory, thread, 0);
    }
    assert_eq!(pooled(&ctx), 0);
    for block in blocks {
        assert_eq!(call(&ctx, &mut memory, KERNEL, "HeapValidate", &[1, 0, block]), 0);
    }
}

#[test]
fn a_block_freed_without_a_look_at_the_programs_memory_is_freed_by_the_next_call() {
    let (ctx, mut memory) = program();
    let block = call(&ctx, &mut memory, HEAP, "malloc", &[200]) as u32;
    let heap = ctx.shared.borrow().heap.same();
    // (The heap's own books: its class's size, and no change in place.)
    assert_eq!(heap.size_of(block), Some(208));
    assert!(!heap.resize_in_place(block, 100));
    let of_its_size = |heap: &crate::win32::GuestHeap| heap.blocks().iter().filter(|&&(_, extent)| extent == 208).count();
    let before = of_its_size(&heap);
    assert!(heap.free(block));
    assert!(heap.free(block), "twice: once");
    assert_eq!(of_its_size(&heap), before, "not yet");
    call(&ctx, &mut memory, HEAP, "malloc", &[16]);
    assert_eq!(of_its_size(&heap), before - 1);
}

#[test]
fn a_call_without_the_lock_fills_and_empties_the_lists_once_they_are_there() {
    let (ctx, mut memory) = program();
    let heap = ctx.shared.borrow().heap.same();
    let teb = Some(memory.current_tib());
    // Nothing of the pool is there yet: the usual way, nothing done.
    assert_eq!(lockless::heap_call_of("malloc", &[64], &heap, 1, teb, &mut memory), None);
    assert_eq!(pooled(&ctx), 0);
    let first = call(&ctx, &mut memory, HEAP, "malloc", &[64]);
    // From here on without the lock: blocks off the list, new ones, and
    // back onto it.
    let blocks: Vec<u64> = (0..100).map(|_| lockless::heap_call_of("malloc", &[64], &heap, 1, teb, &mut memory).unwrap()).collect();
    assert!(blocks.iter().all(|&block| block != first && block % 16 == 0));
    for &block in &blocks {
        assert_eq!(call(&ctx, &mut memory, HEAP, "_msize", &[block]), 64);
        assert_eq!(lockless::heap_call_of("free", &[block], &heap, 1, teb, &mut memory), Some(0));
    }
    assert!(pooled(&ctx) <= 1 + crate::win32::POOL_CAP as usize);
    // Freed twice: the usual way, which does nothing.
    assert_eq!(lockless::heap_call_of("free", &[blocks[0]], &heap, 1, teb, &mut memory), None);
    // realloc of one of them, a block of 0 bytes and a big one as before.
    let grown = lockless::heap_call_of("realloc", &[first, 1000], &heap, 1, teb, &mut memory).unwrap();
    assert_eq!(heap.size_of(grown as u32), Some(1000));
    let big = lockless::heap_call_of("malloc", &[4096], &heap, 1, teb, &mut memory).unwrap();
    assert_eq!(lockless::heap_call_of("free", &[big], &heap, 1, teb, &mut memory), Some(0));
    // A process without the pool (no TEB given): the heap's own blocks.
    let plain = lockless::heap_call_of("malloc", &[64], &heap, 1, None, &mut memory).unwrap();
    assert_eq!(heap.size_of(plain as u32), Some(64));
}

#[test]
fn a_process_that_cannot_have_the_tables_gets_the_heaps_own_blocks() {
    let (ctx, mut memory) = program();
    memory.can_map = false;
    let untouched = ctx.shared.borrow().heap.blocks();
    let block = call(&ctx, &mut memory, HEAP, "malloc", &[42]);
    assert_eq!(pooled(&ctx), 0);
    assert_eq!(call(&ctx, &mut memory, HEAP, "_msize", &[block]), 42);
    call(&ctx, &mut memory, HEAP, "free", &[block]);
    assert_eq!(ctx.shared.borrow().heap.blocks(), untouched, "nothing of the pool's is left in the heap");
}
