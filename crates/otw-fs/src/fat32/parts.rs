//! Parts of files: read from where they are, without the rest of the file
//! (#1806). Opening a file read it whole, and a program that opened a
//! 172 MB DLL to check a few headers (Firefox's updater, its hash checks)
//! read all of it from a USB stick, again for each open.
//!
//! A file's place on the volume is its cluster chain, which the FAT holds
//! a link at a time: finding where byte n is walked the chain from its
//! start, for every read. A chain walked is kept ([`Chains`]) as runs of
//! neighbouring clusters ([`Extents`]), by the file's first cluster, until
//! a write changes it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{collections::BTreeMap, sync::Arc, vec::Vec};

use super::{normalize_path, Fat32Entry, Fat32Error, Fat32FileSystem, END_OF_CHAIN};

#[cfg(test)]
mod tests;

/// A file's clusters as runs of neighbouring ones: (the index in the file
/// of the run's first cluster, that cluster, how many).
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Extents {
    runs: Vec<(u32, u32, u32)>,
}

impl Extents {
    pub(super) fn from_chain(chain: &[u32]) -> Self {
        let mut runs: Vec<(u32, u32, u32)> = Vec::new();
        for (index, &cluster) in chain.iter().enumerate() {
            match runs.last_mut() {
                Some((_, first, count)) if *first + *count == cluster => *count += 1,
                _ => runs.push((index as u32, cluster, 1)),
            }
        }
        Self { runs }
    }

    /// How many clusters.
    pub(super) fn clusters(&self) -> u32 {
        self.runs.last().map_or(0, |&(index, _, count)| index + count)
    }

    /// The file's `index`th cluster and how many follow it on the volume
    /// in its run (itself included).
    pub(super) fn find(&self, index: u32) -> Option<(u32, u32)> {
        let at = self.runs.partition_point(|&(first, _, count)| first + count <= index);
        let &(first, cluster, count) = self.runs.get(at)?;
        (first <= index).then(|| (cluster + (index - first), count - (index - first)))
    }

    /// The clusters, in order.
    #[cfg(test)]
    pub(super) fn chain(&self) -> Vec<u32> {
        self.runs.iter().flat_map(|&(_, cluster, count)| cluster..cluster + count).collect()
    }
}

/// Files' chains walked, by first cluster. A write that changes a chain
/// forgets it (`Fat32FileSystem::forget_chain`); each forgetting counts,
/// and a chain walked across one is not kept (it may be from before).
#[derive(Default)]
pub(super) struct Chains {
    by_first: BTreeMap<u32, Arc<Extents>>,
    generation: u64,
}

impl Chains {
    /// How many chains are kept at most (then all are let go).
    const KEPT: usize = 4096;
}

impl Fat32FileSystem {
    fn chains(&self) -> std::sync::MutexGuard<'_, Chains> {
        self.chains.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The chain from `first`, walked once and kept.
    pub(super) fn extents(&self, first: u32) -> Result<Arc<Extents>, Fat32Error> {
        let generation = {
            let chains = self.chains();
            if let Some(extents) = chains.by_first.get(&first) {
                return Ok(extents.clone());
            }
            chains.generation
        };
        let extents = Arc::new(Extents::from_chain(&self.walk(first)?));
        let mut chains = self.chains();
        if chains.generation == generation {
            if chains.by_first.len() >= Chains::KEPT {
                chains.by_first.clear();
            }
            chains.by_first.insert(first, extents.clone());
        }
        Ok(extents)
    }

    /// The chain from `first` is about to change (or be given back).
    pub(super) fn forget_chain(&self, first: u32) {
        let mut chains = self.chains();
        chains.by_first.remove(&first);
        chains.generation += 1;
    }

    /// Chains may have changed anywhere (lost clusters given back, a
    /// chain shared by two entries).
    pub(super) fn forget_chains(&self) {
        let mut chains = self.chains();
        chains.by_first.clear();
        chains.generation += 1;
    }

    /// The chain from `first`, the FAT read 64 KiB at a time (a link a
    /// read was 44,000 reads for a 172 MB file of 4 KiB clusters).
    fn walk(&self, first: u32) -> Result<Vec<u32>, Fat32Error> {
        const WINDOW: u32 = 16 * 1024;
        let end = self.cluster_count + 2;
        if first < 2 || first >= end {
            return Err(Fat32Error::InvalidCluster(first));
        }
        let fat_start = self.reserved_sectors as u64 * self.bytes_per_sector as u64;
        let mut window: Option<u32> = None;
        let mut entries = Vec::new();
        let mut chain = Vec::new();
        let mut current = first;
        loop {
            // (Longer than the volume: it goes round in a loop.)
            if current < 2 || current >= end || chain.len() as u32 >= self.cluster_count {
                return Err(Fat32Error::BrokenChain(current));
            }
            chain.push(current);
            let start = current / WINDOW * WINDOW;
            if window != Some(start) {
                entries.resize(WINDOW.min(end - start) as usize * 4, 0);
                self.volume.read_at(fat_start + start as u64 * 4, &mut entries)?;
                window = Some(start);
            }
            let at = (current - start) as usize * 4;
            let next = u32::from_le_bytes(entries[at..at + 4].try_into().unwrap()) & END_OF_CHAIN;
            // 0x0FFFFFF8 and up end a chain (0x0FFFFFF7: a bad cluster).
            if !(2..0x0FFF_FFF7).contains(&next) {
                return Ok(chain);
            }
            current = next;
        }
    }

    /// Up to `buffer.len()` bytes of the file at `path` from `offset`:
    /// how many (0 at or past its end).
    pub fn read_at(&self, path: &str, offset: u64, buffer: &mut [u8]) -> Result<usize, Fat32Error> {
        if normalize_path(path).is_empty() {
            return Err(Fat32Error::IsADirectory(path.into()));
        }
        let entry = self.entry(path)?;
        self.read_entry_at(&entry, offset, buffer)
    }

    /// `read_at` of the file `entry`.
    pub fn read_entry_at(&self, entry: &Fat32Entry, offset: u64, buffer: &mut [u8]) -> Result<usize, Fat32Error> {
        if entry.is_directory() {
            return Err(Fat32Error::IsADirectory(entry.name.clone()));
        }
        let size = entry.size as u64;
        if offset >= size || buffer.is_empty() {
            return Ok(0);
        }
        let n = (buffer.len() as u64).min(size - offset) as usize;
        if entry.cluster < 2 {
            return Err(Fat32Error::BrokenChain(entry.cluster));
        }
        let extents = self.extents(entry.cluster)?;
        let cluster_bytes = self.sectors_per_cluster as u64 * self.bytes_per_sector as u64;
        let mut done = 0;
        while done < n {
            let at = offset + done as u64;
            let (cluster, run) = extents.find((at / cluster_bytes) as u32).ok_or(Fat32Error::BrokenChain(entry.cluster))?;
            let within = at % cluster_bytes;
            let take = ((run as u64 * cluster_bytes - within) as usize).min(n - done);
            self.volume.read_at(self.cluster_offset(cluster)? + within, &mut buffer[done..done + take])?;
            done += take;
        }
        Ok(n)
    }
}
