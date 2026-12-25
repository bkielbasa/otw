//! A disk in memory for the tests of the install: sparse (a sector never
//! written is zeros, so a disk of hundreds of gigabytes costs nothing),
//! every write and flush kept in order (to replay an install a sector at
//! a time, as a power cut would leave it), and sectors that fail on
//! demand.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use std::sync::Mutex;

use super::device::{within, BlockDevice};

/// What was done to a disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// These bytes (whole sectors) written at this sector.
    Write(u64, Vec<u8>),
    Flush,
}

#[derive(Clone, Default)]
struct State {
    sectors: BTreeMap<u64, Vec<u8>>,
    log: Vec<Op>,
    /// Sectors that cannot be read, and that cannot be written.
    bad_reads: Vec<u64>,
    bad_writes: Vec<u64>,
    /// Sectors that take a write and keep something else.
    corrupt: Vec<u64>,
    /// Write calls left before every write fails (the disk went away).
    writes_left: Option<u64>,
    fail_flush: bool,
}

pub struct MemDisk {
    sector_size: u32,
    sectors: u64,
    state: Mutex<State>,
}

impl MemDisk {
    pub fn new(sectors: u64, sector_size: u32) -> Self {
        Self { sector_size, sectors, state: Mutex::new(State::default()) }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The same contents on another disk (nothing in its log, nothing
    /// failing).
    pub fn copy(&self) -> Self {
        Self { sector_size: self.sector_size, sectors: self.sectors, state: Mutex::new(State { sectors: self.state().sectors.clone(), ..State::default() }) }
    }

    /// Every write and flush so far, in order.
    pub fn log(&self) -> Vec<Op> {
        self.state().log.clone()
    }

    /// Put one sector's bytes at `lba`, outside the log (to make a disk
    /// up, or to replay another's log).
    pub fn put(&self, lba: u64, sector: &[u8]) {
        assert_eq!(sector.len(), self.sector_size as usize);
        assert!(lba < self.sectors);
        let mut state = self.state();
        if sector.iter().all(|&b| b == 0) {
            state.sectors.remove(&lba);
        } else {
            state.sectors.insert(lba, sector.to_vec());
        }
    }

    /// `put` for bytes over several sectors.
    pub fn put_bytes(&self, lba: u64, bytes: &[u8]) {
        for (i, sector) in bytes.chunks(self.sector_size as usize).enumerate() {
            let mut whole = sector.to_vec();
            whole.resize(self.sector_size as usize, 0);
            self.put(lba + i as u64, &whole);
        }
    }

    /// The sectors that are not zeros, with their bytes.
    pub fn contents(&self) -> BTreeMap<u64, Vec<u8>> {
        self.state().sectors.clone()
    }

    /// The sectors of `count` from `lba`.
    pub fn bytes(&self, lba: u64, count: u64) -> Vec<u8> {
        let mut buffer = vec![0u8; (count * self.sector_size as u64) as usize];
        self.read(lba, &mut buffer).unwrap();
        buffer
    }

    /// Put `table` on the disk: the protective MBR and both copies.
    pub fn put_table(&self, table: &super::gpt::Table) {
        let image = table.image(self.sectors, self.sector_size);
        self.put_bytes(0, &image.mbr);
        self.put_bytes(1, &image.primary_header);
        self.put_bytes(image.primary_entries_lba, &image.entries);
        self.put_bytes(image.backup_entries_lba, &image.entries);
        self.put_bytes(image.backup_header_lba, &image.backup_header);
    }

    pub fn fail_read(&self, lba: u64) {
        self.state().bad_reads.push(lba);
    }

    pub fn fail_write(&self, lba: u64) {
        self.state().bad_writes.push(lba);
    }

    /// Have sector `lba` keep other bytes than those written to it.
    pub fn corrupt(&self, lba: u64) {
        self.state().corrupt.push(lba);
    }

    /// Let `writes` more write calls through, then fail every one.
    pub fn fail_after_writes(&self, writes: u64) {
        self.state().writes_left = Some(writes);
    }

    pub fn fail_flush(&self) {
        self.state().fail_flush = true;
    }

    /// How many write calls there were.
    pub fn writes(&self) -> usize {
        self.state().log.iter().filter(|op| matches!(op, Op::Write(..))).count()
    }
}

impl BlockDevice for MemDisk {
    fn sector_size(&self) -> u32 {
        self.sector_size
    }

    fn sectors(&self) -> u64 {
        self.sectors
    }

    fn read(&self, lba: u64, buffer: &mut [u8]) -> Result<(), &'static str> {
        let size = self.sector_size as usize;
        if buffer.len() % size != 0 || !within(lba, (buffer.len() / size) as u64, self.sectors) {
            return Err("a read that is not whole sectors of the disk");
        }
        let state = self.state();
        for (i, sector) in buffer.chunks_mut(size).enumerate() {
            let at = lba + i as u64;
            if state.bad_reads.contains(&at) {
                return Err("a sector cannot be read");
            }
            match state.sectors.get(&at) {
                Some(bytes) => sector.copy_from_slice(bytes),
                None => sector.fill(0),
            }
        }
        Ok(())
    }

    fn write(&self, lba: u64, data: &[u8]) -> Result<(), &'static str> {
        let size = self.sector_size as usize;
        if data.len() % size != 0 || !within(lba, (data.len() / size) as u64, self.sectors) {
            return Err("a write that is not whole sectors of the disk");
        }
        let mut state = self.state();
        match &mut state.writes_left {
            Some(0) => return Err("the disk does not answer"),
            Some(left) => *left -= 1,
            None => {}
        }
        let count = (data.len() / size) as u64;
        if state.bad_writes.iter().any(|&bad| bad >= lba && bad < lba + count) {
            return Err("a sector cannot be written");
        }
        for (i, sector) in data.chunks(size).enumerate() {
            let at = lba + i as u64;
            if state.corrupt.contains(&at) {
                let mut wrong = sector.to_vec();
                wrong[0] ^= 0x40;
                state.sectors.insert(at, wrong);
            } else if sector.iter().all(|&b| b == 0) {
                state.sectors.remove(&at);
            } else {
                state.sectors.insert(at, sector.to_vec());
            }
        }
        state.log.push(Op::Write(lba, data.to_vec()));
        Ok(())
    }

    fn flush(&self) -> Result<(), &'static str> {
        let mut state = self.state();
        if state.fail_flush {
            return Err("the disk's cache cannot be written out");
        }
        state.log.push(Op::Flush);
        Ok(())
    }
}
