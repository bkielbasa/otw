//! The guest heap: best-fit blocks, moveable memory and the C runtime's per-heap facts.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Best-fit guest heap with coalescing free blocks. Block bookkeeping lives
/// on the host, so guest overruns cannot corrupt the allocator itself.
///
/// It has a lock of its own, as a heap does on Windows (`HeapAlloc`
/// serialises on the heap, not on the process): the bare-metal kernel
/// answers the C runtime's `malloc` and `free` with it, without the
/// process's lock (`lockless::heap_call`, #203). Under the process's lock
/// the subsystem uses it as before; [`GuestHeap::same`] gives the kernel
/// the same heap, a clone a copy of it.
pub struct GuestHeap(std::sync::Arc<std::sync::Mutex<HeapBlocks>>);

/// The free ranges, by address (what a freed block joins) and by length
/// (which one a new block takes). Looking through them in address order
/// for the first that is long enough cost a program with a long list of
/// small holes a walk of all of them for each `malloc`: PrusaSlicer's main
/// thread stood in it for minutes (#2981).
#[derive(Clone, Debug, Default)]
struct FreeSpace {
    by_address: std::collections::BTreeMap<u32, u32>,
    by_length: std::collections::BTreeSet<(u32, u32)>,
}

impl FreeSpace {
    fn insert(&mut self, start: u32, length: u32) {
        self.remove(start);
        self.by_address.insert(start, length);
        self.by_length.insert((length, start));
    }

    /// Takes the range at `start` out: its length, if there is one.
    fn remove(&mut self, start: u32) -> Option<u32> {
        let length = self.by_address.remove(&start)?;
        self.by_length.remove(&(length, start));
        Some(length)
    }

    /// The shortest range of at least `length` bytes, the lowest of equals.
    fn best(&self, length: u32) -> Option<(u32, u32)> {
        self.by_length.range((length, 0)..).next().map(|&(length, start)| (start, length))
    }

    /// The range that starts before `address`, the nearest one.
    fn before(&self, address: u32) -> Option<(u32, u32)> {
        self.by_address.range(..address).next_back().map(|(&start, &length)| (start, length))
    }

    /// Address and length of each, in address order.
    fn iter(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.by_address.iter().map(|(&start, &length)| (start, length))
    }

    fn largest(&self) -> u32 {
        self.by_length.last().map_or(0, |&(length, _)| length)
    }
}

#[derive(Clone, Debug)]
struct HeapBlocks {
    free: FreeSpace,
    /// Each block in use: how much of the heap it takes (its size rounded
    /// up to 16 bytes) and the size the program asked for, which is what
    /// `HeapSize`, `GlobalSize` and `_msize` answer (#656).
    used: HashMap<u32, (u32, u32)>,
    /// What the C runtime keeps of its heap, with the heap's lock, so that
    /// its calls can be answered without the process's (#213):
    /// `_aligned_malloc`'s blocks (the address it gave, the block's own),
    aligned: HashMap<u32, u32>,
    /// each thread's `errno` and `_doserrno` (`ucrt::errno_block`),
    errno: HashMap<u32, u32>,
    /// what `getenv` answered for a name (upper case; 0: not set),
    /// until the environment changes (`forget_getenv`),
    getenv: HashMap<Vec<u8>, u32>,
    /// and the stream (`FILE`) whose characters go to the kernel's log as
    /// they are (stderr, without a console; 0: none known), until its
    /// descriptor, the standard handles or the console change (#220), and
    /// the thread that has its lock (`ucrt::stream_lock`): that one's
    /// alone, so that no other's come between.
    log_stream: (u32, u32),
    /// `GMEM_MOVEABLE`/`LMEM_MOVEABLE` blocks, by their handle (#661).
    moveable: HashMap<u32, Moveable>,
    /// Their data blocks: the handle each belongs to (`GlobalHandle`).
    moveable_data: HashMap<u32, u32>,
    /// The small blocks a 64-bit program's own code takes and gives back
    /// (`heap_pool`, #3028).
    pool: pool::Pool,
}

/// A moveable block's handle: its data block (0 while it is discarded),
/// how often it is locked and whether it may be discarded. As on Windows
/// NT, the handle is the address of a slot in the heap, 8-aligned plus 4,
/// whose 32 bits are the data's address and the 32 before them its flags
/// and lock count (Wine's `struct mem_entry`): code that reads the pointer
/// through the handle (`*(void **)hMem`) finds it there (#661).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Moveable {
    pub data: u32,
    pub lock: u8,
    pub discardable: bool,
    pub ddeshare: bool,
}

impl Default for HeapBlocks {
    fn default() -> Self {
        let mut free = FreeSpace::default();
        // Keep the first page unused so a null-adjacent pointer never aliases.
        free.insert(HEAP_BASE + 0x1000, HEAP_SIZE - 0x1000);
        Self {
            free,
            used: HashMap::new(),
            aligned: HashMap::new(),
            errno: HashMap::new(),
            getenv: HashMap::new(),
            log_stream: (0, 0),
            moveable: HashMap::new(),
            moveable_data: HashMap::new(),
            pool: pool::Pool::default(),
        }
    }
}

impl HeapBlocks {
    fn alloc(&mut self, size: u32) -> Option<u32> {
        let extent = size.max(1).checked_add(15)? & !15;
        let (start, length) = self.free.best(extent)?;
        self.free.remove(start);
        if length > extent {
            self.free.insert(start + extent, length - extent);
        }
        self.used.insert(start, (extent, size));
        Some(start)
    }

    fn free(&mut self, address: u32) -> bool {
        let Some((size, _)) = self.used.remove(&address) else {
            return false;
        };
        let mut start = address;
        let mut length = size;
        if let Some((prev, prev_len)) = self.free.before(start) {
            if prev + prev_len == start {
                self.free.remove(prev);
                start = prev;
                length += prev_len;
            }
        }
        if let Some(next_len) = self.free.remove(start + length) {
            length += next_len;
        }
        self.free.insert(start, length);
        true
    }
}

impl Default for GuestHeap {
    fn default() -> Self {
        Self(std::sync::Arc::new(std::sync::Mutex::new(HeapBlocks::default())))
    }
}

/// A copy, with blocks of its own.
impl Clone for GuestHeap {
    fn clone(&self) -> Self {
        Self(std::sync::Arc::new(std::sync::Mutex::new(self.blocks_now().clone())))
    }
}

impl core::fmt::Debug for GuestHeap {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.blocks_now().fmt(f)
    }
}

impl GuestHeap {
    fn blocks_now(&self) -> std::sync::MutexGuard<'_, HeapBlocks> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The same heap (not a copy): for answering calls without the
    /// process's lock.
    pub fn same(&self) -> Self {
        Self(self.0.clone())
    }

    /// Empty again, as a new process's (the same heap: whoever has it
    /// through `same` sees the new one).
    pub fn reset(&self) {
        *self.blocks_now() = HeapBlocks::default();
    }

    /// A block of `size` bytes (0 too: a block of its own, as Windows
    /// gives), taking `size` rounded up to 16 bytes of the heap.
    pub fn alloc(&self, size: u32) -> Option<u32> {
        self.blocks_now().alloc(size)
    }

    /// The blocks in use: address and how much of the heap each takes.
    pub fn blocks(&self) -> Vec<(u32, u32)> {
        let mut blocks: Vec<(u32, u32)> = self.blocks_now().used.iter().map(|(&a, &(extent, _))| (a, extent)).collect();
        blocks.sort_unstable();
        blocks
    }

    /// (A block the program's own code takes and gives back, `heap_pool`:
    /// nothing here says whether the program has it now or one of its
    /// threads keeps it for the next `malloc`. The next heap call that
    /// can look frees it, if the program has it: `pool_free` is the call
    /// for a pointer a program gives.)
    pub fn free(&self, address: u32) -> bool {
        let mut blocks = self.blocks_now();
        if blocks.pool.holds(address) {
            blocks.pool.free_later(address);
            return true;
        }
        blocks.free(address)
    }

    /// Take `[start, end)` out of the free space (a program image mapped
    /// inside the heap's range).
    pub fn reserve(&self, start: u32, end: u32) {
        let mut blocks = self.blocks_now();
        let overlapping: Vec<(u32, u32)> = blocks
            .free
            .iter()
            .filter(|&(block, length)| block < end && block + length > start)
            .collect();
        for (block, length) in overlapping {
            blocks.free.remove(block);
            if block < start {
                blocks.free.insert(block, start - block);
            }
            if block + length > end {
                blocks.free.insert(end, block + length - end);
            }
        }
    }

    /// More free space (a region the CPU has mapped).
    pub fn add_range(&self, start: u32, length: u32) {
        self.blocks_now().free.insert(start, length);
    }

    /// Every block, in use or free, in address order: its address, how
    /// much of the heap it takes and, in use, the size asked for
    /// (HeapWalk, #2197).
    pub fn entries(&self) -> Vec<(u32, u32, Option<u32>)> {
        let blocks = self.blocks_now();
        let mut all: Vec<(u32, u32, Option<u32>)> = blocks.used.iter().map(|(&a, &(extent, size))| (a, extent, Some(size))).collect();
        all.extend(blocks.free.iter().map(|(a, length)| (a, length, None)));
        all.sort_unstable_by_key(|&(a, _, _)| a);
        all
    }

    /// The size a block was asked for (`HeapSize`, `GlobalSize`,
    /// `_msize`: 42 for a block of 42 bytes, not the 48 it takes).
    pub fn size_of(&self, address: u32) -> Option<u32> {
        self.blocks_now().used.get(&address).map(|&(_, size)| size)
    }

    /// The largest free range of the heap's (`HeapCompact`, #2152).
    pub fn largest_free(&self) -> u32 {
        self.blocks_now().free.largest()
    }

    /// How much of the heap a block takes: its size rounded up to 16
    /// bytes, what it can grow to where it is.
    pub fn extent_of(&self, address: u32) -> Option<u32> {
        self.blocks_now().used.get(&address).map(|&(extent, _)| extent)
    }

    /// A block's new size, where it is (`HeapReAlloc`, `realloc`), if it
    /// fits in the heap the block takes: false (nothing done) if it does
    /// not, or `address` is no block.
    pub fn resize_in_place(&self, address: u32, size: u32) -> bool {
        let mut blocks = self.blocks_now();
        // (Its size is in the program's memory: `pool_settle` first.)
        if blocks.pool.holds(address) {
            return false;
        }
        match blocks.used.get_mut(&address) {
            Some((extent, requested)) if size <= *extent => {
                *requested = size;
                true
            }
            _ => false,
        }
    }

    /// `_aligned_malloc(size, alignment)` (and `_aligned_offset_malloc`:
    /// `offset` bytes into the block aligned): a block `alignment` (a
    /// power of two, at least 16) larger, kept for `aligned_free`.
    pub fn aligned_alloc(&self, size: u32, alignment: u32, offset: u32) -> Option<u32> {
        let alignment = alignment.max(16).checked_next_power_of_two()?;
        let base = self.alloc(size.checked_add(alignment)?.checked_add(offset)?)?;
        let aligned = ((u64::from(base) + u64::from(offset) + u64::from(alignment) - 1) & !(u64::from(alignment) - 1)) - u64::from(offset);
        self.blocks_now().aligned.insert(aligned as u32, base);
        Some(aligned as u32)
    }

    /// The block `aligned_alloc` gave `aligned` from, and how many bytes
    /// are left in it from there.
    pub fn aligned_block(&self, aligned: u32) -> Option<(u32, u32)> {
        let blocks = self.blocks_now();
        let base = *blocks.aligned.get(&aligned)?;
        Some((base, blocks.used.get(&base)?.0.saturating_sub(aligned - base)))
    }

    /// `_aligned_free`: false for an address `aligned_alloc` did not give.
    pub fn aligned_free(&self, aligned: u32) -> bool {
        let base = self.blocks_now().aligned.remove(&aligned);
        base.is_some_and(|base| self.free(base))
    }

    /// A thread's `errno` block, if it has one.
    pub fn errno_of(&self, thread: u32) -> Option<u32> {
        self.blocks_now().errno.get(&thread).copied()
    }

    /// Give a thread its `errno` block (None: the thread ended; the block
    /// it had, returned, is the caller's to free).
    pub fn set_errno_of(&self, thread: u32, block: Option<u32>) -> Option<u32> {
        let mut blocks = self.blocks_now();
        match block {
            Some(block) => blocks.errno.insert(thread, block),
            None => blocks.errno.remove(&thread),
        }
    }

    /// What `getenv` answered for `name` (upper case) last.
    pub fn getenv_answer(&self, name: &[u8]) -> Option<u32> {
        self.blocks_now().getenv.get(name).copied()
    }

    /// Note what `getenv` answered for `name` (upper case).
    pub fn note_getenv(&self, name: Vec<u8>, value: u32) {
        let mut blocks = self.blocks_now();
        // (A program asking for ever new names must not fill memory.)
        if blocks.getenv.len() >= 256 {
            blocks.getenv.clear();
        }
        blocks.getenv.insert(name, value);
    }

    /// The environment changed: `getenv` must look again.
    pub fn forget_getenv(&self) {
        self.blocks_now().getenv.clear();
    }

    /// The stream whose `fputc` goes to the kernel's log as it is
    /// (stderr, while the process has no console; 0: none known), and the
    /// thread whose it does: the one that has the stream's lock.
    pub fn log_stream(&self) -> (u32, u32) {
        self.blocks_now().log_stream
    }

    /// Note it (0: none, or no longer).
    pub fn set_log_stream(&self, file: u32, thread: u32) {
        self.blocks_now().log_stream = (file, thread);
    }

    /// `thread` no longer has the lock of the stream noted.
    pub fn forget_log_stream_of(&self, thread: u32) {
        let mut blocks = self.blocks_now();
        if blocks.log_stream.1 == thread {
            blocks.log_stream = (0, 0);
        }
    }

    /// A new moveable block's handle (`GlobalAlloc(GMEM_MOVEABLE)`), with
    /// `data` (0: discarded, as one of 0 bytes is): its slot is a block of
    /// the heap, the handle 4 bytes into it. The slot's bytes are the
    /// caller's to write (`kernel32::write_handle_slot`).
    pub fn new_moveable(&self, data: u32, discardable: bool, ddeshare: bool) -> Option<u32> {
        let slot = self.alloc(8)?;
        let handle = slot + 4;
        let mut blocks = self.blocks_now();
        blocks.moveable.insert(handle, Moveable { data, lock: 0, discardable, ddeshare });
        if data != 0 {
            blocks.moveable_data.insert(data, handle);
        }
        Some(handle)
    }

    /// The moveable block `handle` is, if it is one.
    pub fn moveable(&self, handle: u32) -> Option<Moveable> {
        self.blocks_now().moveable.get(&handle).copied()
    }

    /// Change a moveable block (its data moved, discarded or revived, its
    /// lock count): false if `handle` is none.
    pub fn set_moveable(&self, handle: u32, moveable: Moveable) -> bool {
        let mut blocks = self.blocks_now();
        let Some(old) = blocks.moveable.get_mut(&handle) else { return false };
        let old_data = std::mem::replace(old, moveable).data;
        if old_data != moveable.data {
            if old_data != 0 {
                blocks.moveable_data.remove(&old_data);
            }
            if moveable.data != 0 {
                blocks.moveable_data.insert(moveable.data, handle);
            }
        }
        true
    }

    /// The moveable block whose data is at `data`, if one's is.
    pub fn moveable_of_data(&self, data: u32) -> Option<u32> {
        self.blocks_now().moveable_data.get(&data).copied()
    }

    /// Free a moveable block, its data and its handle's slot: false if
    /// `handle` is none.
    pub fn free_moveable(&self, handle: u32) -> bool {
        let Some(moveable) = self.blocks_now().moveable.remove(&handle) else { return false };
        if moveable.data != 0 {
            self.blocks_now().moveable_data.remove(&moveable.data);
            self.free(moveable.data);
        }
        self.free(handle - 4);
        true
    }

    /// An HGLOBAL's (or HLOCAL's) data, where the subsystem reads or
    /// frees one a program gave it (the clipboard, a stream on it, an
    /// edit control's buffer): its address and size. A fixed block is
    /// its own data; a moveable one's is where its handle says (none
    /// while discarded). None for what is no block.
    pub fn global_data(&self, handle: u32) -> Option<(u32, u32)> {
        let blocks = self.blocks_now();
        if let Some(moveable) = blocks.moveable.get(&handle) {
            let size = blocks.used.get(&moveable.data).map_or(0, |&(_, size)| size);
            return (moveable.data != 0).then_some((moveable.data, size));
        }
        if blocks.moveable_data.contains_key(&handle) {
            return None;
        }
        blocks.used.get(&handle).map(|&(_, size)| (handle, size))
    }

    /// `GlobalFree` of an HGLOBAL the subsystem was given: a moveable
    /// block with its handle, a fixed one as it is. False for what is no
    /// block (a moveable block's data is not one: Windows refuses it).
    pub fn global_free(&self, handle: u32) -> bool {
        if self.free_moveable(handle) {
            return true;
        }
        if self.moveable_of_data(handle).is_some() {
            return false;
        }
        self.free(handle)
    }

    /// Find the allocation containing `address`, for GlobalHandle.
    pub fn block_containing(&self, address: u32) -> Option<u32> {
        self.blocks_now()
            .used
            .iter()
            .find(|(start, (extent, _))| address >= **start && address < **start + *extent)
            .map(|(start, _)| *start)
    }
}

#[path = "heap_pool.rs"]
mod pool;
pub use pool::{PoolMemory, PoolState, Pooled, POOL_CAP, POOL_CLASSES_AT, POOL_CLASS_BYTES, POOL_SMALL_MAX, POOL_TEB_CACHE};

pub(super) struct NoGuestMemory;

impl GuestMemory for NoGuestMemory {
    fn read_bytes(&mut self, _va: u32, _len: usize) -> Option<Vec<u8>> {
        None
    }
    fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
        None
    }
    fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
        None
    }
}
