//! The two guards every byte of an install passes on its way to the
//! disk: a [`Fence`] (a disk that takes writes only to the sectors the
//! plan names) and a [`SpanVolume`] (one partition of it as a volume for
//! the file system, which cannot reach a sector outside the partition).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{sync::Arc, vec, vec::Vec};

/// What a [`Fence`] says to a write it refuses.
pub const OUTSIDE: &str = "a write outside the sectors the install may write was refused";

use super::device::{within, BlockDevice};
use super::plan::Span;
use crate::fat32::{Fat32Error, Volume};

/// A disk that refuses a write to any sector outside `allowed`, whatever
/// asks for it.
pub struct Fence {
    device: Arc<dyn BlockDevice>,
    allowed: Vec<Span>,
}

impl Fence {
    pub fn new(device: Arc<dyn BlockDevice>, allowed: Vec<Span>) -> Self {
        Self { device, allowed }
    }
}

impl BlockDevice for Fence {
    fn sector_size(&self) -> u32 {
        self.device.sector_size()
    }

    fn sectors(&self) -> u64 {
        self.device.sectors()
    }

    fn read(&self, lba: u64, buffer: &mut [u8]) -> Result<(), &'static str> {
        self.device.read(lba, buffer)
    }

    fn write(&self, lba: u64, data: &[u8]) -> Result<(), &'static str> {
        let size = self.sector_size() as usize;
        let count = (data.len() / size) as u64;
        let inside = data.len() % size == 0 && count > 0 && within(lba, count, self.sectors()) && self.allowed.iter().any(|span| lba >= span.first && lba + count - 1 <= span.last);
        if !inside {
            return Err(OUTSIDE);
        }
        self.device.write(lba, data)
    }

    fn flush(&self) -> Result<(), &'static str> {
        self.device.flush()
    }
}

/// A run of a disk's sectors as a volume.
pub struct SpanVolume {
    device: Arc<dyn BlockDevice>,
    span: Span,
    sector: u64,
}

impl SpanVolume {
    /// None when `span` is not all on the disk.
    pub fn new(device: Arc<dyn BlockDevice>, span: Span) -> Option<Self> {
        let sector = device.sector_size() as u64;
        (span.first <= span.last && span.last < device.sectors()).then_some(Self { device, span, sector })
    }

    /// The sectors `length` bytes at `offset` lie in: the first's number
    /// on the disk, how many, and where in the first the bytes start.
    fn place(&self, offset: u64, length: usize) -> Result<(u64, u64, usize), Fat32Error> {
        let end = offset.checked_add(length as u64).filter(|&end| end <= self.size()).ok_or(Fat32Error::OutOfBounds(offset, length))?;
        let first = offset / self.sector;
        Ok((self.span.first + first, end.div_ceil(self.sector) - first, (offset % self.sector) as usize))
    }
}

impl Volume for SpanVolume {
    fn size(&self) -> u64 {
        self.span.sectors() * self.sector
    }

    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<(), Fat32Error> {
        if buffer.is_empty() {
            return Ok(());
        }
        let (lba, count, skip) = self.place(offset, buffer.len())?;
        if skip == 0 && buffer.len() as u64 % self.sector == 0 {
            return self.device.read(lba, buffer).map_err(Fat32Error::Io);
        }
        let mut whole = vec![0u8; (count * self.sector) as usize];
        self.device.read(lba, &mut whole).map_err(Fat32Error::Io)?;
        buffer.copy_from_slice(&whole[skip..skip + buffer.len()]);
        Ok(())
    }

    fn writable(&self) -> bool {
        true
    }

    fn write_at(&self, offset: u64, data: &[u8]) -> Result<(), Fat32Error> {
        if data.is_empty() {
            return Ok(());
        }
        let (lba, count, skip) = self.place(offset, data.len())?;
        if skip == 0 && data.len() as u64 % self.sector == 0 {
            return self.device.write(lba, data).map_err(Fat32Error::Io);
        }
        // Part of a sector: the rest of it stays as it is on the disk.
        let mut whole = vec![0u8; (count * self.sector) as usize];
        self.device.read(lba, &mut whole).map_err(Fat32Error::Io)?;
        whole[skip..skip + data.len()].copy_from_slice(data);
        self.device.write(lba, &whole).map_err(Fat32Error::Io)
    }

    fn flush(&self) -> Result<(), Fat32Error> {
        self.device.flush().map_err(Fat32Error::Io)
    }
}
