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
//!
//! Which block goes first (#1827): Firefox's first start downloads and
//! stages an update (about 370 MB written), and with every block kept
//! alike, what it wrote pushed Firefox's own files out: its second start
//! read 349 MB from the stick again. Blocks are kept in three groups
//! ([`Class`]), and the least recently used of the first group that has
//! any goes first: blocks written and not read since, then blocks read
//! once (or read ahead), then blocks read again a while after they were
//! first read (no more than three quarters of the cache: a block of them
//! past that is moved back with those read once). A burst of writes or
//! one long read through a big file then drops only its own kind.
//!
//! Neighbouring blocks not kept are read from the disk in one command
//! (up to [`MOST_AT_ONCE`]), and a file system reading a file from start
//! to end asks for what follows before it is needed ([`Volume::prefetch`]):
//! 64 KiB read at a time was a command (milliseconds on a USB stick) for
//! each.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{collections::BTreeMap, sync::Arc, vec, vec::Vec};

use super::{Fat32Error, Volume};

#[cfg(test)]
mod tests;

/// The bytes of a block, what is kept at a time.
pub const BLOCK: u64 = 64 * 1024;

/// The most bytes read from the disk in one command: neighbouring blocks
/// not kept are read together (a driver splits it into the transfers its
/// device takes: a USB stick's 64 or 256 KiB).
pub const MOST_AT_ONCE: u64 = 1 << 20;

/// How often (in blocks kept) the cache asks how much it may keep.
const ASK_EVERY: u32 = 64;

/// A block read again at least this many uses of the cache after it was
/// first read is one used again; sooner, it is the same read going on (a
/// file read 4 KiB at a time uses each block sixteen times in a row).
pub const AGAIN: u64 = 1024;

/// Which blocks go first: the lowest group's least recently used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    /// Written (whole) and not read since.
    Written,
    /// Read once (or read ahead and not read yet).
    Once,
    /// Read again a while after it was first read.
    Again,
}

struct Entry {
    class: Class,
    /// When last used (its place in `by_use`).
    used: u64,
    /// When first read; None if not yet (written, or read ahead).
    first: Option<u64>,
    data: Arc<Vec<u8>>,
}

/// A volume (`inner`, read and written in whole sectors of `sector`
/// bytes from a sector's start) through a cache of its blocks. Writes go
/// to `inner` at once, the sectors they change, and into the cache.
pub struct CachedVolume<V: Volume> {
    inner: V,
    sector: u64,
    /// How many bytes the cache may keep, asked with how many it keeps.
    limit: fn(usize) -> usize,
    cache: std::sync::Mutex<Cache>,
}

struct Cache {
    blocks: BTreeMap<u64, Entry>,
    /// The blocks by group, then by when they were last used.
    by_use: BTreeMap<(Class, u64), u64>,
    clock: u64,
    /// The bytes of the blocks kept, of those read again, and how many may
    /// be kept.
    bytes: usize,
    again: usize,
    limit: usize,
    /// Blocks kept since the limit was last asked.
    kept: u32,
    /// Writes so far: a block read from the disk while one was made may
    /// be old, and is not kept.
    writes: u64,
}

impl Cache {
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// Block `index`, used now (read).
    fn get(&mut self, index: u64) -> Option<Arc<Vec<u8>>> {
        let now = self.tick();
        let entry = self.blocks.get_mut(&index)?;
        self.by_use.remove(&(entry.class, entry.used));
        match (entry.class, entry.first) {
            (Class::Once, Some(first)) if now - first >= AGAIN => {
                entry.class = Class::Again;
                self.again += entry.data.len();
            }
            (_, None) => {
                entry.class = Class::Once;
                entry.first = Some(now);
            }
            _ => {}
        }
        entry.used = now;
        self.by_use.insert((entry.class, now), index);
        let data = entry.data.clone();
        self.balance();
        Some(data)
    }

    /// Block `index` if kept, not counted as a use.
    fn peek(&self, index: u64) -> Option<Arc<Vec<u8>>> {
        self.blocks.get(&index).map(|entry| entry.data.clone())
    }

    fn remove(&mut self, index: u64) -> Option<Entry> {
        let entry = self.blocks.remove(&index)?;
        self.by_use.remove(&(entry.class, entry.used));
        self.bytes -= entry.data.len();
        if entry.class == Class::Again {
            self.again -= entry.data.len();
        }
        Some(entry)
    }

    /// Keep `data` as block `index`, read now (`read`) or ahead: whether
    /// the limit should be asked.
    fn insert(&mut self, index: u64, data: Arc<Vec<u8>>, class: Class, read: bool) -> bool {
        self.remove(index);
        let now = self.tick();
        self.bytes += data.len();
        self.blocks.insert(index, Entry { class, used: now, first: read.then_some(now), data });
        self.by_use.insert((class, now), index);
        self.trim();
        self.kept += 1;
        self.kept % ASK_EVERY == 0
    }

    /// Block `index` written with `data`: kept in its group if it was
    /// kept, else with those written.
    fn written(&mut self, index: u64, data: Arc<Vec<u8>>) -> bool {
        match self.blocks.get_mut(&index) {
            Some(entry) => {
                let (old, new) = (entry.data.len(), data.len());
                if entry.class == Class::Again {
                    self.again = self.again - old + new;
                }
                entry.data = data;
                self.bytes = self.bytes - old + new;
                self.trim();
                false
            }
            None => self.insert(index, data, Class::Written, false),
        }
    }

    /// Drop the least recently used blocks of the lowest group while there
    /// are more than the limit lets keep.
    fn trim(&mut self) {
        while self.bytes > self.limit {
            let Some((_, index)) = self.by_use.pop_first() else { break };
            if let Some(entry) = self.blocks.remove(&index) {
                self.bytes -= entry.data.len();
                if entry.class == Class::Again {
                    self.again -= entry.data.len();
                }
            }
        }
        self.balance();
    }

    /// Those read again keep no more than three quarters of the limit:
    /// past that, their least recently used go back with those read once
    /// (as just used), so that a new file read twice can still come in.
    fn balance(&mut self) {
        while self.again > self.limit / 4 * 3 {
            let Some((&(class, used), &index)) = self.by_use.range((Class::Again, 0)..).next() else { break };
            self.by_use.remove(&(class, used));
            let now = self.tick();
            let Some(entry) = self.blocks.get_mut(&index) else { break };
            entry.class = Class::Once;
            entry.used = now;
            entry.first = Some(now);
            self.again -= entry.data.len();
            self.by_use.insert((Class::Once, now), index);
        }
    }
}

/// What a partition's cache keeps at least, and at most.
pub const CACHE_LEAST: usize = 32 << 20;
pub const CACHE_MOST: usize = 4 << 30;

/// What a partition's cache may keep (#1806, #1827), of a machine with
/// `total` bytes of memory, `free` of them free, the cache keeping `kept`:
/// it may grow while a quarter of the memory stays free, up to a quarter
/// of it (from [`CACHE_LEAST`] to [`CACHE_MOST`]), gives back what free
/// memory falls short of a quarter, and keeps the least while less than
/// an eighth is free (programs need it more). A USB stick's random reads
/// cost milliseconds each, the memory a laptop has to spare much less.
pub fn share_of_memory(total: usize, free: usize, kept: usize) -> usize {
    if free < total / 8 {
        return CACHE_LEAST;
    }
    let most = (total / 4).clamp(CACHE_LEAST, CACHE_MOST);
    let wanted = (kept + free).saturating_sub(total / 4);
    wanted.clamp(CACHE_LEAST, most)
}

impl<V: Volume> CachedVolume<V> {
    pub fn new(inner: V, sector: usize, limit: fn(usize) -> usize) -> Self {
        let cache = Cache { blocks: BTreeMap::new(), by_use: BTreeMap::new(), clock: 0, bytes: 0, again: 0, limit: limit(0), kept: 0, writes: 0 };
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

    /// Ask how much may be kept (without the cache locked: the kernel's
    /// limit looks at its heap).
    fn ask(&self) {
        let kept = self.lock().bytes;
        let limit = (self.limit)(kept);
        let mut cache = self.lock();
        cache.limit = limit;
        cache.trim();
    }

    /// The blocks from `first` that `found` lacks, read from the disk,
    /// neighbours in one command, and kept (read now, or ahead): unless a
    /// write was made since `writes` (then they may be old).
    fn fill(&self, first: u64, found: &mut [Option<Arc<Vec<u8>>>], writes: u64, ahead: bool) -> Result<(), Fat32Error> {
        let mut at = 0;
        while at < found.len() {
            if found[at].is_some() {
                at += 1;
                continue;
            }
            let mut end = at;
            while end < found.len() && found[end].is_none() {
                end += 1;
            }
            let lengths: Vec<usize> = (at..end).map(|i| self.block_length(first + i as u64)).collect();
            let mut data = vec![0u8; lengths.iter().sum()];
            self.inner.read_at((first + at as u64) * BLOCK, &mut data)?;
            let mut ask = false;
            {
                let mut cache = self.lock();
                let keep = cache.writes == writes;
                let mut from = 0;
                for (i, length) in (at..end).zip(lengths) {
                    let block = Arc::new(data[from..from + length].to_vec());
                    from += length;
                    if keep {
                        ask |= cache.insert(first + i as u64, block.clone(), Class::Once, !ahead);
                    }
                    found[i] = Some(block);
                }
            }
            if ask {
                self.ask();
            }
            at = end;
        }
        Ok(())
    }

    /// Blocks at a time looked up and read (a read's or a read ahead's).
    const CHUNK: u64 = MOST_AT_ONCE / BLOCK;
}

impl<V: Volume> Volume for CachedVolume<V> {
    fn size(&self) -> u64 {
        self.inner.size()
    }

    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<(), Fat32Error> {
        if offset + buffer.len() as u64 > self.size() {
            return Err(Fat32Error::OutOfBounds(offset, buffer.len()));
        }
        if buffer.is_empty() {
            return Ok(());
        }
        let (first, last) = (offset / BLOCK, (offset + buffer.len() as u64 - 1) / BLOCK);
        let mut done = 0;
        let mut index = first;
        while index <= last {
            let count = (last + 1 - index).min(Self::CHUNK);
            let (mut found, writes) = {
                let mut cache = self.lock();
                let found: Vec<_> = (index..index + count).map(|i| cache.get(i)).collect();
                (found, cache.writes)
            };
            self.fill(index, &mut found, writes, false)?;
            for block in found.iter().flatten() {
                let at = offset + done as u64;
                let within = (at % BLOCK) as usize;
                let n = (buffer.len() - done).min(block.len() - within);
                buffer[done..done + n].copy_from_slice(&block[within..within + n]);
                done += n;
            }
            index += count;
        }
        Ok(())
    }

    fn prefetch(&self, offset: u64, length: u64) {
        let end = (offset + length).min(self.size());
        if offset >= end {
            return;
        }
        let (first, last) = (offset / BLOCK, (end - 1) / BLOCK);
        let mut index = first;
        while index <= last {
            let (mut found, writes) = {
                let cache = self.lock();
                // (A command starts at a block not kept.)
                while index <= last && cache.blocks.contains_key(&index) {
                    index += 1;
                }
                let count = (last + 1 - index).min(Self::CHUNK);
                let found: Vec<_> = (index..index + count).map(|i| cache.peek(i)).collect();
                (found, cache.writes)
            };
            let count = found.len() as u64;
            if count == 0 {
                return;
            }
            // (Only ahead: a read that fails is the read's to report.)
            if self.fill(index, &mut found, writes, true).is_err() {
                return;
            }
            index += count;
        }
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
            let (first, end) = (within / sector * sector, (within + n).div_ceil(sector) * sector);
            let whole = within == 0 && n == length;
            let kept = if whole { None } else { self.lock().peek(index) };
            if whole || kept.is_some() {
                // The block with the new bytes in, kept.
                let mut block = kept.map_or_else(Vec::new, |kept| kept.as_ref().clone());
                block.resize(length, 0);
                block[within..within + n].copy_from_slice(&data[done..done + n]);
                self.lock().writes += 1;
                let written = self.inner.write_at(index * BLOCK + first as u64, &block[first..end]);
                let ask = {
                    let mut cache = self.lock();
                    cache.writes += 1;
                    if written.is_err() {
                        // What the sectors hold now is not known: read
                        // again, not given as they were (#2872).
                        cache.remove(index);
                    }
                    written.is_ok() && cache.written(index, Arc::new(block))
                };
                written?;
                if ask {
                    self.ask();
                }
            } else {
                // A block not kept: its sectors that change written, those
                // changed in part read first; nothing kept (#1827: a
                // download written in pages read the blocks it wrote).
                let mut sectors = vec![0u8; end - first];
                let base = index * BLOCK + first as u64;
                if within % sector != 0 {
                    self.inner.read_at(base, &mut sectors[..sector])?;
                }
                if (within + n) % sector != 0 && (end - first > sector || within % sector == 0) {
                    let last = end - first - sector;
                    self.inner.read_at(base + last as u64, &mut sectors[last..])?;
                }
                sectors[within - first..within - first + n].copy_from_slice(&data[done..done + n]);
                self.lock().writes += 1;
                let written = self.inner.write_at(base, &sectors);
                let mut cache = self.lock();
                cache.writes += 1;
                // (Read meanwhile, before the write began: old now.)
                cache.remove(index);
                drop(cache);
                written?;
            }
            done += n;
        }
        Ok(())
    }

    fn flush(&self) -> Result<(), Fat32Error> {
        self.inner.flush()
    }

    /// (Writes go through to the volume at once: nothing of the cache's
    /// to write first.)
    fn sync(&self) -> Result<(), Fat32Error> {
        self.inner.sync()
    }

    fn lost_writes(&self) -> bool {
        self.inner.lost_writes()
    }
}
