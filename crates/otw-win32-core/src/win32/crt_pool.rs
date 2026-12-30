//! The heap's small blocks that a 64-bit program's own code takes and
//! gives back (`heap_pool`, #3028), for the calls that are given the
//! program's memory: what `malloc`, `free`, `_msize`, `realloc`,
//! `HeapFree`, `HeapSize`, `HeapReAlloc` and `HeapValidate` ask before
//! they turn to the heap's own books.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::{GuestMemory, POOL_BASE};
use crate::win32::{ApiContext, PoolMemory, PoolState, Pooled};

/// The program's memory under the process's lock: any of it, and new
/// memory for the tables.
pub(crate) struct Whole<'a>(pub &'a mut dyn GuestMemory);

impl PoolMemory for Whole<'_> {
    fn read(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes(va, len)
    }
    fn write(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes(va, bytes)
    }
    fn can_map(&self) -> bool {
        true
    }
    fn map(&mut self, size: u32) -> Option<u32> {
        self.0.map_region(POOL_BASE, size)
    }
}

/// The program's memory for a call answered without the process's lock:
/// what is there already.
pub(crate) struct Present<'a>(pub &'a mut dyn crate::win32::lockless::Memory);

impl PoolMemory for Present<'_> {
    fn read(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.read_present(u64::from(va), len)
    }
    fn write(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.write_present(u64::from(va), bytes)
    }
}

/// Whether programs get the pool at all: not with `OTW_NO_HEAP_POOL` set
/// (to measure without it; the kernel has no such variable).
pub fn enabled() -> bool {
    use core::sync::atomic::{AtomicU8, Ordering};
    static ENABLED: AtomicU8 = AtomicU8::new(0);
    match ENABLED.load(Ordering::Relaxed) {
        0 => {
            let on = std::env::var_os("OTW_NO_HEAP_POOL").is_none();
            ENABLED.store(if on { 1 } else { 2 }, Ordering::Relaxed);
            on
        }
        value => value == 1,
    }
}

/// The calling thread's TEB, in a process whose code uses the pool: a
/// 64-bit x86 one.
fn teb(ctx: &ApiContext, memory: &dyn GuestMemory) -> Option<u32> {
    if memory.ptr_size() != 8 || memory.is_arm64() || ctx.shared.borrow().arm64 || !enabled() {
        return None;
    }
    Some(memory.current_tib()).filter(|&teb| teb != 0)
}

/// `malloc(size)` of a small block: one of the pool's, or None (a block
/// of the heap's own then, as before).
pub(crate) fn alloc(ctx: &ApiContext, memory: &mut dyn GuestMemory, size: u64) -> Option<u32> {
    let size = u32::try_from(size).ok().filter(|&size| size != 0 && size <= crate::win32::POOL_SMALL_MAX)?;
    let teb = teb(ctx, memory)?;
    let (heap, thread) = (ctx.shared.borrow().heap.same(), memory.current_thread());
    match heap.pool_alloc(&mut Whole(memory), thread, teb, size) {
        Pooled::Block(block) => Some(block),
        Pooled::Refused | Pooled::Unavailable => None,
    }
}

/// `free(address)`, `HeapFree`: false for what is no block the program
/// has (nothing done, as before).
pub(crate) fn free(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32) -> bool {
    let (heap, thread) = (ctx.shared.borrow().heap.same(), memory.current_thread());
    match heap.pool_free(&mut Whole(memory), thread, address) {
        PoolState::NotPooled => heap.free(address),
        PoolState::InUse(_) => true,
        PoolState::NotInUse | PoolState::Refused => false,
    }
}

/// The size the block at `address` was asked for (`_msize`, `HeapSize`,
/// `HeapValidate`): None for what is no block the program has.
pub(crate) fn size_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32) -> Option<u32> {
    let heap = ctx.shared.borrow().heap.same();
    match heap.pool_state(&mut Whole(memory), address) {
        PoolState::NotPooled => heap.size_of(address),
        PoolState::InUse(size) => Some(size),
        PoolState::NotInUse | PoolState::Refused => None,
    }
}

/// Before a call that changes the block at `address` where it is, or
/// frees it by the heap's own books (`realloc`, `HeapReAlloc`, `_expand`,
/// `LocalFree`): one of the pool's that the program has is a block like
/// any other from here on. False: one of the pool's the program does not
/// have (freed already), which is no block to such a call.
pub(crate) fn settle(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32) -> bool {
    let heap = ctx.shared.borrow().heap.same();
    !matches!(heap.pool_settle(&mut Whole(memory), address), PoolState::NotInUse | PoolState::Refused)
}

/// A thread has ended: the blocks it kept are free again.
pub(crate) fn thread_exited(ctx: &ApiContext, memory: &mut dyn GuestMemory, thread: u32) {
    let heap = ctx.shared.borrow().heap.same();
    let teb = memory.thread_teb(thread).and_then(|teb| u32::try_from(teb).ok());
    heap.pool_thread_ended(&mut Whole(memory), thread, teb);
}

#[cfg(test)]
#[path = "crt_pool_tests.rs"]
mod tests;
