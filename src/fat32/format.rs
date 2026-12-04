//! An empty FAT32 volume laid out as `scripts/make-disk.py` makes drive C:
//! (32 reserved sectors, FSInfo in sector 1, the boot sector's backup in
//! 6, two FATs with exactly enough entries for the clusters, the root
//! directory in cluster 2): for tests of what is done to such volumes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{vec, vec::Vec};

/// An empty volume of `sectors` 512-byte sectors, `sectors_per_cluster`
/// to a cluster, labelled `label`.
pub fn format(sectors: u32, sectors_per_cluster: u32, label: &str) -> Vec<u8> {
    const SECTOR: usize = 512;
    let reserved = 32u32;
    // As make-disk.py sizes it: an entry for each cluster the whole
    // volume would hold.
    let fat_sectors = (sectors / sectors_per_cluster * 4).div_ceil(SECTOR as u32);
    let data_start = reserved + 2 * fat_sectors;
    let clusters = (sectors - data_start) / sectors_per_cluster;
    let mut image = vec![0u8; sectors as usize * SECTOR];
    let mut boot = [0u8; SECTOR];
    boot[0..3].copy_from_slice(&[0xEB, 0x58, 0x90]);
    boot[3..11].copy_from_slice(b"OTW     ");
    boot[11..13].copy_from_slice(&(SECTOR as u16).to_le_bytes());
    boot[13] = sectors_per_cluster as u8;
    boot[14..16].copy_from_slice(&(reserved as u16).to_le_bytes());
    boot[16] = 2;
    boot[21] = 0xF8;
    boot[24..26].copy_from_slice(&63u16.to_le_bytes());
    boot[26..28].copy_from_slice(&255u16.to_le_bytes());
    boot[32..36].copy_from_slice(&sectors.to_le_bytes());
    boot[36..40].copy_from_slice(&fat_sectors.to_le_bytes());
    boot[44..48].copy_from_slice(&2u32.to_le_bytes());
    boot[48..50].copy_from_slice(&1u16.to_le_bytes());
    boot[50..52].copy_from_slice(&6u16.to_le_bytes());
    boot[64] = 0x80;
    boot[66] = 0x29;
    let mut name = [b' '; 11];
    for (slot, byte) in name.iter_mut().zip(label.bytes()) {
        *slot = byte.to_ascii_uppercase();
    }
    boot[71..82].copy_from_slice(&name);
    boot[82..90].copy_from_slice(b"FAT32   ");
    boot[510..512].copy_from_slice(&[0x55, 0xAA]);
    let mut info = [0u8; SECTOR];
    info[0..4].copy_from_slice(&0x41615252u32.to_le_bytes());
    info[484..488].copy_from_slice(&0x61417272u32.to_le_bytes());
    info[488..492].copy_from_slice(&(clusters - 1).to_le_bytes());
    info[492..496].copy_from_slice(&3u32.to_le_bytes());
    info[510..512].copy_from_slice(&[0x55, 0xAA]);
    for base in [0, 6] {
        image[base * SECTOR..(base + 1) * SECTOR].copy_from_slice(&boot);
        image[(base + 1) * SECTOR..(base + 2) * SECTOR].copy_from_slice(&info);
        image[(base + 2) * SECTOR + 510..(base + 3) * SECTOR].copy_from_slice(&[0x55, 0xAA]);
    }
    for copy in 0..2 {
        let at = (reserved + copy * fat_sectors) as usize * SECTOR;
        for (i, entry) in [0x0FFF_FFF8u32, 0x0FFF_FFFF, 0x0FFF_FFFF].iter().enumerate() {
            image[at + i * 4..at + i * 4 + 4].copy_from_slice(&entry.to_le_bytes());
        }
    }
    // The root's label entry.
    let root = data_start as usize * SECTOR;
    image[root..root + 11].copy_from_slice(&name);
    image[root + 11] = 0x08;
    image
}
