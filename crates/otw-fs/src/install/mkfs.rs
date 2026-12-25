//! An empty FAT32 file system made on a volume (a new partition): the
//! layout of `fat32::format` and `scripts/make-disk.py` — 32 reserved
//! sectors, FSInfo in sector 1, the boot sector's backup in 6, two FATs,
//! the root directory in cluster 2 — written through the volume, only
//! the sectors that hold it (the data clusters keep what they held; no
//! entry points at them).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{string::String, vec};

use crate::fat32::{Fat32Error, Volume};

const SECTOR: u64 = 512;
const RESERVED: u64 = 32;
/// The fewest clusters a FAT32 volume has (fewer is FAT16 to every
/// reader), and the most.
const LEAST_CLUSTERS: u64 = 65_525;
const MOST_CLUSTERS: u64 = 0x0FFF_FFF5;

/// The layout of a volume of `sectors` 512-byte sectors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub sectors: u32,
    pub sectors_per_cluster: u32,
    pub fat_sectors: u32,
    pub clusters: u32,
}

impl Layout {
    /// 2 KiB clusters to 256 MiB (the boot partition's), 4 KiB to 8
    /// GiB, 8 KiB to 16 GiB, 16 KiB to 32 GiB, 32 KiB above: what
    /// Windows' format takes.
    pub fn of(sectors: u64) -> Result<Self, String> {
        let bytes = sectors * SECTOR;
        let sectors_per_cluster: u64 = match bytes >> 20 {
            0..=256 => 4,
            257..=8192 => 8,
            8193..=16384 => 16,
            16385..=32768 => 32,
            _ => 64,
        };
        if sectors > u32::MAX as u64 {
            return Err(format!("{sectors} sectors are more than a FAT32 volume can have"));
        }
        // An entry for each cluster the whole volume would hold, as
        // make-disk.py sizes it: never fewer than the clusters and two.
        let fat_sectors = (sectors / sectors_per_cluster * 4).div_ceil(SECTOR);
        let data_start = RESERVED + 2 * fat_sectors;
        let clusters = sectors.saturating_sub(data_start) / sectors_per_cluster;
        if !(LEAST_CLUSTERS..=MOST_CLUSTERS).contains(&clusters) || fat_sectors * SECTOR / 4 < clusters + 2 {
            return Err(format!("{sectors} sectors make {clusters} clusters: not a FAT32 volume"));
        }
        Ok(Self { sectors: sectors as u32, sectors_per_cluster: sectors_per_cluster as u32, fat_sectors: fat_sectors as u32, clusters: clusters as u32 })
    }

    pub fn data_start(&self) -> u64 {
        RESERVED + 2 * self.fat_sectors as u64
    }
}

fn disk(error: Fat32Error) -> String {
    format!("the new file system could not be written: {error}")
}

/// Make `volume` an empty FAT32 volume labelled `label` with the serial
/// number `serial`; `hidden` is the partition's first sector on its
/// disk.
pub fn format(volume: &dyn Volume, label: &str, serial: u32, hidden: u64) -> Result<Layout, String> {
    if volume.size() % SECTOR != 0 {
        return Err("the partition is not whole 512-byte sectors".into());
    }
    let layout = Layout::of(volume.size() / SECTOR)?;
    let mut boot = [0u8; SECTOR as usize];
    boot[0..3].copy_from_slice(&[0xEB, 0x58, 0x90]);
    boot[3..11].copy_from_slice(b"OTW     ");
    boot[11..13].copy_from_slice(&(SECTOR as u16).to_le_bytes());
    boot[13] = layout.sectors_per_cluster as u8;
    boot[14..16].copy_from_slice(&(RESERVED as u16).to_le_bytes());
    boot[16] = 2;
    boot[21] = 0xF8;
    boot[24..26].copy_from_slice(&63u16.to_le_bytes());
    boot[26..28].copy_from_slice(&255u16.to_le_bytes());
    boot[28..32].copy_from_slice(&(hidden.min(u32::MAX as u64) as u32).to_le_bytes());
    boot[32..36].copy_from_slice(&layout.sectors.to_le_bytes());
    boot[36..40].copy_from_slice(&layout.fat_sectors.to_le_bytes());
    boot[44..48].copy_from_slice(&2u32.to_le_bytes());
    boot[48..50].copy_from_slice(&1u16.to_le_bytes());
    boot[50..52].copy_from_slice(&6u16.to_le_bytes());
    boot[64] = 0x80;
    boot[66] = 0x29;
    boot[67..71].copy_from_slice(&serial.to_le_bytes());
    let mut name = [b' '; 11];
    for (slot, byte) in name.iter_mut().zip(label.bytes()) {
        *slot = byte.to_ascii_uppercase();
    }
    boot[71..82].copy_from_slice(&name);
    boot[82..90].copy_from_slice(b"FAT32   ");
    boot[510..512].copy_from_slice(&[0x55, 0xAA]);
    let mut info = [0u8; SECTOR as usize];
    info[0..4].copy_from_slice(&0x41615252u32.to_le_bytes());
    info[484..488].copy_from_slice(&0x61417272u32.to_le_bytes());
    info[488..492].copy_from_slice(&(layout.clusters - 1).to_le_bytes());
    info[492..496].copy_from_slice(&3u32.to_le_bytes());
    info[510..512].copy_from_slice(&[0x55, 0xAA]);
    let mut reserved = vec![0u8; (RESERVED * SECTOR) as usize];
    for base in [0usize, 6] {
        let at = base * SECTOR as usize;
        reserved[at..at + 512].copy_from_slice(&boot);
        reserved[at + 512..at + 1024].copy_from_slice(&info);
        reserved[at + 1024 + 510..at + 1536].copy_from_slice(&[0x55, 0xAA]);
    }
    // The FATs and the root directory first, the boot sector last: a
    // volume cut off part-way has no boot sector, and is no volume.
    let zeros = vec![0u8; 1 << 20];
    for copy in 0..2u64 {
        let start = (RESERVED + copy * layout.fat_sectors as u64) * SECTOR;
        let end = start + layout.fat_sectors as u64 * SECTOR;
        let mut at = start;
        while at < end {
            let take = ((end - at) as usize).min(zeros.len());
            if at == start {
                // The media and end-of-chain entries, and the root's
                // cluster (the end of its chain).
                let mut first = zeros[..take].to_vec();
                for (i, entry) in [0x0FFF_FFF8u32, 0x0FFF_FFFF, 0x0FFF_FFFF].iter().enumerate() {
                    first[i * 4..i * 4 + 4].copy_from_slice(&entry.to_le_bytes());
                }
                volume.write_at(at, &first).map_err(disk)?;
            } else {
                volume.write_at(at, &zeros[..take]).map_err(disk)?;
            }
            at += take as u64;
        }
    }
    let mut root = vec![0u8; layout.sectors_per_cluster as usize * SECTOR as usize];
    root[0..11].copy_from_slice(&name);
    root[11] = 0x08;
    volume.write_at(layout.data_start() * SECTOR, &root).map_err(disk)?;
    volume.write_at(0, &reserved).map_err(disk)?;
    Ok(layout)
}
