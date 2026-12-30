//! Small blocks a 64-bit program's own code takes and gives back (#3028).
//!
//! `malloc` and `free` were a system call each: PrusaSlicer 2.9.8 makes
//! 157 million of them on its first start, and on the bare-metal kernel a
//! call costs microseconds. A block of 1 to [`POOL_SMALL_MAX`] bytes now
//! comes from a list its thread keeps, in OTW's machine code in the
//! program (`ucrt::heap_native`), and goes back onto the list of the
//! thread that frees it. Only an empty list (filled with several blocks at
//! once) and a full one (half of it given back) make a call.
//!
//! The heap's own books stay here, where the program cannot write: every
//! such block is a block in use of the heap's, of its class's size (16
//! bytes apart), marked as one of the pool's. What the program's memory
//! says in addition, and the program's code reads and writes:
//!
//! - whether the program has the block and how many bytes it asked for
//!   (`_msize`, `HeapSize`): 16 bits for each 16 bytes of the heap, 0 for
//!   a block no `malloc` gave out (one on a thread's list, any block that
//!   is not the pool's), else the size plus 1. `free` in the program takes
//!   a block by changing that to 0 in one step, so a block freed twice, a
//!   block of another kind and a pointer that is no block all find 0 and
//!   make the call, which answers as before. The tables are found through
//!   a directory by the block's top 8 address bits, one table (2 MiB of
//!   address space, made of zeros as it is touched) for each 16 MiB of
//!   heap that has such blocks;
//! - each thread's lists: a page of the heap, found through the thread's
//!   TEB ([`POOL_TEB_CACHE`], past what Windows keeps there), with the
//!   directory's address and, for each class, a count and up to
//!   [`POOL_CAP`] blocks.
//!
//! Nothing the program's memory says is believed without a look at the
//! books: a block taken off a list is given out only if it is one of the
//! pool's, of that class, and not out already. A program that overwrites
//! its lists harms itself, as it would on Windows, not the heap.
//!
//! No lock is taken in the program: a list is its thread's own, and a
//! block changes hands in one step. A thread stopped or killed in the
//! middle loses at most the one block it had in hand. A thread that ends
//! gives its lists back (`pool_thread_ended`).
//!
//! A call that changes a block where it is (`realloc`, `HeapReAlloc`,
//! `_expand`) first makes it a block like any other (`pool_settle`); the
//! heap's functions that are given no memory treat one of the pool's
//! blocks as in use with its class's size (`GuestHeap::free`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{GuestHeap, HeapBlocks};
use crate::win32::HashMap;

/// The largest block the pool gives.
pub const POOL_SMALL_MAX: u32 = 512;
/// Its classes: 16 bytes apart.
const CLASSES: usize = (POOL_SMALL_MAX / 16) as usize;
/// The most blocks a thread keeps of one class.
pub const POOL_CAP: u32 = 30;
/// A class in a thread's page: its count, then its blocks.
pub const POOL_CLASS_BYTES: u32 = 4 + POOL_CAP * 4;
/// Where the classes begin in a thread's page (the directory's address is
/// at 0).
pub const POOL_CLASSES_AT: u32 = 64;
const CACHE_BYTES: u32 = 4096;
/// Where a 64-bit TEB names its thread's page (32 bits; 0: none yet).
pub const POOL_TEB_CACHE: u32 = 0x1840;
const DIRECTORY_BYTES: u32 = 1024;
const TABLE_BYTES: u32 = 0x20_0000;
/// The most blocks an empty list is filled with (the first time 2, then
/// twice as many each time: a thread that asks once keeps little).
const BATCH_MOST: u8 = 16;

/// The program's memory, as the pool uses it.
pub trait PoolMemory {
    fn read(&mut self, va: u32, len: usize) -> Option<Vec<u8>>;
    fn write(&mut self, va: u32, bytes: &[u8]) -> Option<()>;
    /// Whether [`map`](Self::map) may work at all (not for a call
    /// answered without the process's lock: that one goes the usual way).
    fn can_map(&self) -> bool {
        false
    }
    /// `size` bytes of new memory that reads as zeros.
    fn map(&mut self, _size: u32) -> Option<u32> {
        None
    }
}

/// What `pool_alloc` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pooled {
    Block(u32),
    /// Not this way (the memory is not there for this caller): the usual
    /// way, nothing done.
    Refused,
    /// No block of the pool's: one of the heap's own, as before.
    Unavailable,
}

/// What a block is to the pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolState {
    /// Not one of its blocks: the heap's own books say.
    NotPooled,
    /// Its memory could not be looked at by this caller: the usual way.
    Refused,
    /// On a thread's list, or in nobody's hands: no block the program has.
    NotInUse,
    /// The program has it, of this many bytes.
    InUse(u32),
}

#[derive(Clone, Debug)]
struct Cache {
    page: u32,
    batch: [u8; CLASSES],
}

#[derive(Clone, Debug, Default)]
pub(super) struct Pool {
    /// No pool in this process (no memory for its tables).
    off: bool,
    /// The pool's blocks: each in `used` with its class's size.
    pooled: std::collections::BTreeSet<u32>,
    /// Blocks freed where the program's memory could not be looked at.
    later: Vec<u32>,
    directory: u32,
    /// The table of each 16 MiB of heap (by its top 8 address bits).
    tables: HashMap<u32, u32>,
    /// Each thread's page.
    caches: HashMap<u32, Cache>,
}

impl Pool {
    pub(super) fn holds(&self, address: u32) -> bool {
        self.pooled.contains(&address)
    }

    pub(super) fn free_later(&mut self, address: u32) {
        self.later.push(address);
    }

    /// Where the program's memory says what `block` is.
    fn state_at(&self, block: u32) -> Option<u32> {
        Some(self.tables.get(&(block >> 24))? + ((block & 0x00FF_FFF0) >> 3))
    }
}

fn read_u32(memory: &mut dyn PoolMemory, va: u32) -> Option<u32> {
    memory.read(va, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_u16(memory: &mut dyn PoolMemory, va: u32) -> Option<u32> {
    memory.read(va, 2).map(|b| u32::from(u16::from_le_bytes([b[0], b[1]])))
}

fn write_u16(memory: &mut dyn PoolMemory, va: u32, value: u32) -> Option<()> {
    memory.write(va, &(value as u16).to_le_bytes())
}

/// A class's list as read from a thread's page: its blocks, at most
/// [`POOL_CAP`].
fn list(bytes: &[u8]) -> Vec<u32> {
    let word = |i: usize| u32::from_le_bytes([bytes[i * 4], bytes[i * 4 + 1], bytes[i * 4 + 2], bytes[i * 4 + 3]]);
    let count = word(0).min(POOL_CAP) as usize;
    (1..=count).map(word).collect()
}

/// A list as it is written: the count and the blocks.
fn list_bytes(blocks: &[u32]) -> Vec<u8> {
    let mut bytes = (blocks.len() as u32).to_le_bytes().to_vec();
    bytes.extend(blocks.iter().flat_map(|b| b.to_le_bytes()));
    bytes
}

fn class_at(page: u32, class: u32) -> u32 {
    page + POOL_CLASSES_AT + class * POOL_CLASS_BYTES
}

impl HeapBlocks {
    /// Whether `block` is one of the pool's of `extent` bytes that no
    /// `malloc` gave out: what a list may hold. None: could not look.
    fn listed(&self, memory: &mut dyn PoolMemory, block: u32, extent: u32) -> Option<bool> {
        if !self.pool.holds(block) || self.used.get(&block).map(|&(e, _)| e) != Some(extent) {
            return Some(false);
        }
        Some(read_u16(memory, self.pool.state_at(block)?)? == 0)
    }

    /// The pool's block `address` is the heap's again, free.
    fn unpool(&mut self, address: u32) {
        self.pool.pooled.remove(&address);
        self.free(address);
    }

    /// The blocks freed where nobody could look: those the program had
    /// are freed now.
    fn free_those_left(&mut self, memory: &mut dyn PoolMemory) {
        if self.pool.later.is_empty() {
            return;
        }
        for address in core::mem::take(&mut self.pool.later) {
            let Some(at) = self.pool.state_at(address).filter(|_| self.pool.holds(address)) else { continue };
            match read_u16(memory, at) {
                Some(0) => {}
                Some(_) if write_u16(memory, at, 0).is_some() => self.unpool(address),
                _ => self.pool.later.push(address),
            }
        }
    }

    /// The table for the 16 MiB `block` is in, made if need be.
    fn table_for(&mut self, memory: &mut dyn PoolMemory, block: u32) -> bool {
        let chunk = block >> 24;
        if self.pool.tables.contains_key(&chunk) {
            return true;
        }
        if !memory.can_map() {
            return false;
        }
        let Some(table) = memory.map(TABLE_BYTES) else { return false };
        if self.pool.directory == 0 {
            let Some(directory) = self.alloc(DIRECTORY_BYTES) else { return false };
            if memory.write(directory, &[0; DIRECTORY_BYTES as usize]).is_none() {
                self.free(directory);
                return false;
            }
            self.pool.directory = directory;
        }
        if memory.write(self.pool.directory + chunk * 4, &table.to_le_bytes()).is_none() {
            return false;
        }
        self.pool.tables.insert(chunk, table);
        true
    }

    /// `thread`'s page, made if need be, and named in its TEB.
    fn cache_for(&mut self, memory: &mut dyn PoolMemory, thread: u32, teb: u32) -> Option<u32> {
        if let Some(cache) = self.pool.caches.get(&thread) {
            let page = cache.page;
            // (A thread whose number an earlier thread had: its TEB is new.)
            if read_u32(memory, teb + POOL_TEB_CACHE)? != page {
                memory.write(teb + POOL_TEB_CACHE, &page.to_le_bytes())?;
            }
            return Some(page);
        }
        if !memory.can_map() || self.pool.directory == 0 {
            return None;
        }
        let page = self.alloc(CACHE_BYTES)?;
        let mut bytes = vec![0u8; CACHE_BYTES as usize];
        bytes[..4].copy_from_slice(&self.pool.directory.to_le_bytes());
        if memory.write(page, &bytes).is_none() || memory.write(teb + POOL_TEB_CACHE, &page.to_le_bytes()).is_none() {
            self.free(page);
            return None;
        }
        self.pool.caches.insert(thread, Cache { page, batch: [2; CLASSES] });
        Some(page)
    }
}

impl GuestHeap {
    /// `malloc(size)` of a small block for `thread`, whose TEB is at
    /// `teb`: one from its list, or the first of several new ones, the
    /// rest on its list.
    pub fn pool_alloc(&self, memory: &mut dyn PoolMemory, thread: u32, teb: u32, size: u32) -> Pooled {
        if size == 0 || size > POOL_SMALL_MAX {
            return Pooled::Unavailable;
        }
        let mut blocks = self.blocks_now();
        if blocks.pool.off {
            return Pooled::Unavailable;
        }
        blocks.free_those_left(memory);
        let class = (size - 1) >> 4;
        let extent = (class + 1) * 16;
        // One from the list (this call was not made for an empty one:
        // `calloc`, a pointer to the function).
        if let Some(page) = blocks.pool.caches.get(&thread).map(|c| c.page) {
            let at = class_at(page, class);
            let Some(mut listed) = memory.read(at, POOL_CLASS_BYTES as usize).map(|b| list(&b)) else { return Pooled::Refused };
            while let Some(&block) = listed.last() {
                // (Nothing is changed before all of it can be.)
                let Some(fit) = blocks.listed(memory, block, extent) else { return Pooled::Refused };
                listed.pop();
                let state = blocks.pool.state_at(block).filter(|_| fit);
                if state.is_some_and(|state| write_u16(memory, state, size + 1).is_none()) {
                    return Pooled::Refused;
                }
                if memory.write(at, &(listed.len() as u32).to_le_bytes()).is_none() {
                    // (Still on its list, and marked as given out: the
                    // program's code will not take it; it is left there.)
                    return Pooled::Refused;
                }
                if state.is_some() {
                    return Pooled::Block(block);
                }
            }
        }
        let Some(first) = blocks.alloc(extent) else { return Pooled::Unavailable };
        if !blocks.table_for(memory, first) {
            blocks.free(first);
            if !memory.can_map() {
                return Pooled::Refused;
            }
            blocks.pool.off = true;
            return Pooled::Unavailable;
        }
        let Some(page) = blocks.cache_for(memory, thread, teb) else {
            blocks.free(first);
            return if memory.can_map() { Pooled::Unavailable } else { Pooled::Refused };
        };
        let written = blocks.pool.state_at(first).and_then(|state| write_u16(memory, state, size + 1));
        if written.is_none() {
            blocks.free(first);
            return Pooled::Refused;
        }
        blocks.pool.pooled.insert(first);
        // More of them for the calls to come.
        let batch = blocks.pool.caches.get_mut(&thread).map_or(1, |cache| {
            let batch = cache.batch[class as usize];
            cache.batch[class as usize] = (batch * 2).min(BATCH_MOST);
            batch
        });
        let mut more = Vec::new();
        for _ in 1..batch {
            let Some(block) = blocks.alloc(extent) else { break };
            if !blocks.pool.tables.contains_key(&(block >> 24)) {
                blocks.free(block);
                break;
            }
            more.push(block);
        }
        if memory.write(class_at(page, class), &list_bytes(&more)).is_some() {
            blocks.pool.pooled.extend(more);
        } else {
            for block in more {
                blocks.free(block);
            }
        }
        Pooled::Block(first)
    }

    /// `free(address)` by `thread`: onto its list, if `address` is one of
    /// the pool's blocks and the program has it (`InUse`: done).
    pub fn pool_free(&self, memory: &mut dyn PoolMemory, thread: u32, address: u32) -> PoolState {
        let mut blocks = self.blocks_now();
        if !blocks.pool.holds(address) {
            return PoolState::NotPooled;
        }
        blocks.free_those_left(memory);
        let Some(state) = blocks.pool.state_at(address).filter(|_| blocks.pool.holds(address)) else { return PoolState::NotInUse };
        let size = match read_u16(memory, state) {
            None => return PoolState::Refused,
            Some(0) => return PoolState::NotInUse,
            Some(value) => value - 1,
        };
        let extent = blocks.used.get(&address).map_or(16, |&(extent, _)| extent);
        // Onto the thread's list; a full one gives its older half back
        // first. (Nothing is changed before all of it can be looked at.)
        let mut plan = None;
        if let Some(page) = blocks.pool.caches.get(&thread).map(|c| c.page) {
            let at = class_at(page, extent / 16 - 1);
            let Some(mut listed) = memory.read(at, POOL_CLASS_BYTES as usize).map(|b| list(&b)) else { return PoolState::Refused };
            let mut back = Vec::new();
            if listed.len() as u32 >= POOL_CAP {
                for block in listed.drain(..POOL_CAP as usize / 2) {
                    match blocks.listed(memory, block, extent) {
                        None => return PoolState::Refused,
                        Some(true) => back.push(block),
                        Some(false) => {}
                    }
                }
            }
            listed.push(address);
            plan = Some((at, listed, back));
        }
        if write_u16(memory, state, 0).is_none() {
            return PoolState::Refused;
        }
        match plan {
            Some((at, listed, back)) if memory.write(at, &list_bytes(&listed)).is_some() => {
                for block in back {
                    blocks.unpool(block);
                }
            }
            _ => blocks.unpool(address),
        }
        PoolState::InUse(size)
    }

    /// What `address` is to the pool, and the size the program asked for.
    pub fn pool_state(&self, memory: &mut dyn PoolMemory, address: u32) -> PoolState {
        let blocks = self.blocks_now();
        let Some(state) = blocks.pool.state_at(address).filter(|_| blocks.pool.holds(address)) else { return PoolState::NotPooled };
        match read_u16(memory, state) {
            None => PoolState::Refused,
            Some(0) => PoolState::NotInUse,
            Some(value) => PoolState::InUse(value - 1),
        }
    }

    /// The pool's block `address`, if the program has it (`InUse`), is a
    /// block like any other from now on, of the size the program asked
    /// for: for a call that changes it where it is.
    pub fn pool_settle(&self, memory: &mut dyn PoolMemory, address: u32) -> PoolState {
        let mut blocks = self.blocks_now();
        let Some(state) = blocks.pool.state_at(address).filter(|_| blocks.pool.holds(address)) else { return PoolState::NotPooled };
        let size = match read_u16(memory, state) {
            None => return PoolState::Refused,
            Some(0) => return PoolState::NotInUse,
            Some(value) => value - 1,
        };
        if write_u16(memory, state, 0).is_none() {
            return PoolState::Refused;
        }
        blocks.pool.pooled.remove(&address);
        if let Some((_, asked)) = blocks.used.get_mut(&address) {
            *asked = size;
        }
        PoolState::InUse(size)
    }

    /// `thread` has ended: the blocks on its lists are free again, and
    /// its page. `teb`: its TEB, if that is still there.
    pub fn pool_thread_ended(&self, memory: &mut dyn PoolMemory, thread: u32, teb: Option<u32>) {
        let mut blocks = self.blocks_now();
        let Some(cache) = blocks.pool.caches.remove(&thread) else { return };
        if let Some(teb) = teb {
            let _ = memory.write(teb + POOL_TEB_CACHE, &[0; 4]);
        }
        for class in 0..CLASSES as u32 {
            let Some(listed) = memory.read(class_at(cache.page, class), POOL_CLASS_BYTES as usize).map(|b| list(&b)) else { continue };
            for block in listed {
                if blocks.listed(memory, block, (class + 1) * 16) == Some(true) {
                    blocks.unpool(block);
                }
            }
        }
        blocks.free(cache.page);
    }

    /// How many blocks the pool has, in the program's hands or on lists
    /// (tests, and the kernel's profile).
    pub fn pool_blocks(&self) -> usize {
        self.blocks_now().pool.pooled.len()
    }
}
