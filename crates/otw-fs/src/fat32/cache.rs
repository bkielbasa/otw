//! A volume read a block at a time and kept in a cache, written through
//! it (#1806): a disk's partition as the kernel's file systems see it.
//!
//! The kernel kept 512 blocks (32 MiB) of each partition and dropped the
//! least recently used by looking at every one; a 172 MB DLL read by nine
//! processes (Firefox, its content processes, its updater's hash checks)
//! came from the USB stick nine times. Here the cache's size is asked for
//! (the kernel's: from the memory it has, `limit`), the least recently
//! used block is found in order (`by_use`), and what any file system
//! reads of a block, whichever file or open it is for, is the cache's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{collections::BTreeMap, sync::Arc, vec, vec::Vec};

use super::{Fat32Error, Volume};

#[cfg(test)]
mod tests;

/// The bytes of a block, what is read at a time.
pub const BLOCK: u64 = 64 * 1024;

/// How often (in blocks kept) the cache asks how much it may keep.
const ASK_EVERY: u32 = 64;

/// A volume (`inner`, read and written in whole sectors of `sector`
/// bytes from a sector's start) through a cache of its blocks. Writes go
/// to `inner` at once, the sectors they change, and into the cache.
pub struct CachedVolume<V: Volume> {
    inner: V,
    sector: u64,
    /// How many bytes the cache may keep now.
    limit: fn() -> usize,
    cache: std::sync::Mutex<Cache>,
}

struct Cache {
    /// Blocks by index: when last used, the bytes.
    blocks: BTreeMap<u64, (u64, Arc<Vec<u8>>)>,
    /// The blocks by when they were last used.
    by_use: BTreeMap<u64, u64>,
    clock: u64,
    /// The bytes of the blocks kept, and how many may be.
    bytes: usize,
    limit: usize,
    /// Blocks kept since the limit was last asked.
    kept: u32,
    /// Writes so far: a block read from the disk while one was made may
    /// be old, and is not kept.
    writes: u64,
}

impl Cache {
    fn get(&mut self, index: u64) -> Option<Arc<Vec<u8>>> {
        let entry = self.blocks.get_mut(&index)?;
        self.by_use.remove(&entry.0);
        self.clock += 1;
        entry.0 = self.clock;
        self.by_use.insert(self.clock, index);
        Some(entry.1.clone())
    }

    /// Keep `data` as block `index`: whether the limit should be asked.
    fn insert(&mut self, index: u64, data: Arc<Vec<u8>>) -> bool {
        if let Some((used, old)) = self.blocks.remove(&index) {
            self.by_use.remove(&used);
            self.bytes -= old.len();
        }
        self.clock += 1;
        self.bytes += data.len();
        self.blocks.insert(index, (self.clock, data));
        self.by_use.insert(self.clock, index);
        self.trim();
        self.kept += 1;
        self.kept % ASK_EVERY == 0
    }

    /// Drop the least recently used blocks while there are more than the
    /// limit lets keep.
    fn trim(&mut self) {
        while self.bytes > self.limit {
            let Some((_, index)) = self.by_use.pop_first() else { break };
            if let Some((_, data)) = self.blocks.remove(&index) {
                self.bytes -= data.len();
            }
        }
    }
}

impl<V: Volume> CachedVolume<V> {
    pub fn new(inner: V, sector: usize, limit: fn() -> usize) -> Self {
        let cache = Cache { blocks: BTreeMap::new(), by_use: BTreeMap::new(), clock: 0, bytes: 0, limit: limit(), kept: 0, writes: 0 };
        Self { inner, sector: sector.max(1) as u64, limit, cache: std::sync::Mutex::new(cache) }
    }

    pub fn inner(&self) -> &V {
        &self.inner
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The bytes kept now, and how many may be.
    pub fn kept(&self) -> (usize, usize) {
        let cache = self.lock();
        (cache.bytes, cache.limit)
    }

    /// A block's length in bytes (the last may be shorter), whole sectors.
    fn block_length(&self, index: u64) -> usize {
        (BLOCK.min(self.inner.size() - index * BLOCK).div_ceil(self.sector) * self.sector) as usize
    }

    fn keep(&self, index: u64, data: Arc<Vec<u8>>, writes: Option<u64>) {
        let ask = {
            let mut cache = self.lock();
            if writes.is_some_and(|writes| writes != cache.writes) {
                return;
            }
            cache.insert(index, data)
        };
        if ask {
            // (Asked without the cache locked: the kernel's limit looks at
            // its heap.)
            let limit = (self.limit)();
            let mut cache = self.lock();
            cache.limit = limit;
            cache.trim();
        }
    }

    fn block(&self, index: u64) -> Result<Arc<Vec<u8>>, Fat32Error> {
        let writes = {
            let mut cache = self.lock();
            if let Some(data) = cache.get(index) {
                return Ok(data);
            }
            cache.writes
        };
        let mut data = vec![0u8; self.block_length(index)];
        self.inner.read_at(index * BLOCK, &mut data)?;
        let data = Arc::new(data);
        self.keep(index, data.clone(), Some(writes));
        Ok(data)
    }
}

impl<V: Volume> Volume for CachedVolume<V> {
    fn size(&self) -> u64 {
        self.inner.size()
    }

    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<(), Fat32Error> {
        if offset + buffer.len() as u64 > self.size() {
            return Err(Fat32Error::OutOfBounds(offset, buffer.len()));
        }
        let mut done = 0;
        while done < buffer.len() {
            let at = offset + done as u64;
            let block = self.block(at / BLOCK)?;
            let within = (at % BLOCK) as usize;
            let n = (buffer.len() - done).min(block.len() - within);
            buffer[done..done + n].copy_from_slice(&block[within..within + n]);
            done += n;
        }
        Ok(())
    }

    fn writable(&self) -> bool {
        self.inner.writable()
    }

    fn write_at(&self, offset: u64, data: &[u8]) -> Result<(), Fat32Error> {
        if offset + data.len() as u64 > self.size() {
            return Err(Fat32Error::OutOfBounds(offset, data.len()));
        }
        let sector = self.sector as usize;
        let mut done = 0;
        while done < data.len() {
            let at = offset + done as u64;
            let index = at / BLOCK;
            let within = (at % BLOCK) as usize;
            let length = self.block_length(index);
            let n = (data.len() - done).min(length - within);
            // The block with the new bytes in: read first unless all new.
            let mut block = if within == 0 && n == length { Vec::new() } else { self.block(index)?.as_ref().clone() };
            block.resize(length, 0);
            block[within..within + n].copy_from_slice(&data[done..done + n]);
            // The sectors that changed go to the disk.
            let first = within / sector * sector;
            let end = (within + n).div_ceil(sector) * sector;
            self.lock().writes += 1;
            let written = self.inner.write_at(index * BLOCK + first as u64, &block[first..end]);
            self.lock().writes += 1;
            written?;
            self.keep(index, Arc::new(block), None);
            done += n;
        }
        Ok(())
    }

    fn flush(&self) -> Result<(), Fat32Error> {
        self.inner.flush()
    }
}
