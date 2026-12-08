//! The GUID partition table of a disk image (as `scripts/make-disk.py`
//! writes it): read, and written again for a disk of another size (the
//! backup table moved to the disk's new end, every checksum made again).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};

use otw_vm::archive::crc32::crc32;

pub const SECTOR: u64 = 512;

/// One partition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Partition {
    /// Its index in the table.
    pub index: usize,
    pub name: String,
    pub first: u64,
    pub last: u64,
}

/// A partition table.
#[derive(Clone, Debug)]
pub struct Gpt {
    /// The primary header (its `header size` bytes).
    header: Vec<u8>,
    /// Every entry, as on the disk.
    entries: Vec<u8>,
    entry_size: usize,
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

fn u64_at(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

fn read_at(file: &mut File, at: u64, buffer: &mut [u8]) -> Result<(), String> {
    file.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
    file.read_exact(buffer).map_err(|e| e.to_string())
}

fn write_at(file: &mut File, at: u64, data: &[u8]) -> Result<(), String> {
    file.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
    file.write_all(data).map_err(|e| e.to_string())
}

impl Gpt {
    /// A new table of `partitions` (name, first and last sector), all of
    /// them basic data partitions.
    #[cfg(test)]
    pub fn new(partitions: &[(&str, u64, u64)]) -> Self {
        let mut header = vec![0u8; 92];
        header[0..8].copy_from_slice(b"EFI PART");
        header[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        header[12..16].copy_from_slice(&92u32.to_le_bytes());
        header[40..48].copy_from_slice(&34u64.to_le_bytes());
        header[56..72].copy_from_slice(&[0x42; 16]);
        header[72..80].copy_from_slice(&2u64.to_le_bytes());
        header[80..84].copy_from_slice(&128u32.to_le_bytes());
        header[84..88].copy_from_slice(&128u32.to_le_bytes());
        let mut entries = vec![0u8; 128 * 128];
        for (i, &(name, first, last)) in partitions.iter().enumerate() {
            let entry = &mut entries[i * 128..(i + 1) * 128];
            // EBD0A0A2-B9E5-4433-87C0-68B6B72699C7, mixed-endian.
            entry[0..16].copy_from_slice(&[0xA2, 0xA0, 0xD0, 0xEB, 0xE5, 0xB9, 0x33, 0x44, 0x87, 0xC0, 0x68, 0xB6, 0xB7, 0x26, 0x99, 0xC7]);
            entry[16..32].copy_from_slice(&[i as u8 + 1; 16]);
            entry[32..40].copy_from_slice(&first.to_le_bytes());
            entry[40..48].copy_from_slice(&last.to_le_bytes());
            for (j, unit) in name.encode_utf16().take(36).enumerate() {
                entry[56 + j * 2..58 + j * 2].copy_from_slice(&unit.to_le_bytes());
            }
        }
        Self { header, entries, entry_size: 128 }
    }

    /// The table of an image (its primary copy, checked).
    pub fn read(file: &mut File) -> Result<Self, String> {
        let mut sector = vec![0u8; SECTOR as usize];
        read_at(file, SECTOR, &mut sector)?;
        if &sector[0..8] != b"EFI PART" {
            return Err("no GPT partition table".into());
        }
        let size = u32_at(&sector, 12) as usize;
        if !(92..=SECTOR as usize).contains(&size) {
            return Err(format!("a GPT header of {size} bytes"));
        }
        let mut header = sector[..size].to_vec();
        let stored = u32_at(&header, 16);
        header[16..20].fill(0);
        if crc32(&header) != stored {
            return Err("the GPT header's checksum is wrong".into());
        }
        header[16..20].copy_from_slice(&stored.to_le_bytes());
        let (entries_lba, count, entry_size) = (u64_at(&header, 72), u32_at(&header, 80) as usize, u32_at(&header, 84) as usize);
        if entry_size < 128 || count == 0 || count * entry_size > 1 << 20 {
            return Err(format!("{count} GPT entries of {entry_size} bytes"));
        }
        let mut entries = vec![0u8; count * entry_size];
        read_at(file, entries_lba * SECTOR, &mut entries)?;
        if crc32(&entries) != u32_at(&header, 88) {
            return Err("the GPT entries' checksum is wrong".into());
        }
        Ok(Self { header, entries, entry_size })
    }

    /// The partitions in use.
    pub fn partitions(&self) -> Vec<Partition> {
        self.entries
            .chunks(self.entry_size)
            .enumerate()
            .filter(|(_, e)| e[0..16].iter().any(|&b| b != 0))
            .map(|(index, entry)| {
                let units: Vec<u16> = entry[56..128].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
                Partition { index, name: String::from_utf16_lossy(&units), first: u64_at(entry, 32), last: u64_at(entry, 40) }
            })
            .collect()
    }

    /// The partition named `name`.
    pub fn find(&self, name: &str) -> Result<Partition, String> {
        self.partitions().into_iter().find(|p| p.name == name).ok_or_else(|| format!("no partition named {name}"))
    }

    /// Make partition `index` end at sector `last`.
    pub fn set_last(&mut self, index: usize, last: u64) {
        let at = index * self.entry_size + 40;
        self.entries[at..at + 8].copy_from_slice(&last.to_le_bytes());
    }

    fn entry_sectors(&self) -> u64 {
        (self.entries.len() as u64).div_ceil(SECTOR)
    }

    /// The last sector a partition may use on a disk of `total` sectors.
    pub fn last_usable(&self, total: u64) -> u64 {
        total - 2 - self.entry_sectors()
    }

    /// A header for the copy at `current` (the other at `backup`), its
    /// entries at `entries_lba`, on a disk of `total` sectors.
    fn header_for(&self, current: u64, backup: u64, entries_lba: u64, total: u64) -> Vec<u8> {
        let mut header = self.header.clone();
        header[24..32].copy_from_slice(&current.to_le_bytes());
        header[32..40].copy_from_slice(&backup.to_le_bytes());
        header[48..56].copy_from_slice(&self.last_usable(total).to_le_bytes());
        header[72..80].copy_from_slice(&entries_lba.to_le_bytes());
        header[88..92].copy_from_slice(&crc32(&self.entries).to_le_bytes());
        header[16..20].fill(0);
        let crc = crc32(&header);
        header[16..20].copy_from_slice(&crc.to_le_bytes());
        header
    }

    /// Write the table to a disk of `total` sectors: the protective MBR,
    /// the primary copy (sectors 1 and on) and the backup at the end.
    pub fn write(&self, file: &mut File, total: u64) -> Result<(), String> {
        let primary_entries = u64_at(&self.header, 72);
        let backup_entries = total - 1 - self.entry_sectors();
        let mut mbr = vec![0u8; SECTOR as usize];
        read_at(file, 0, &mut mbr)?;
        if mbr[510..512] != [0x55, 0xAA] || mbr[446 + 4] != 0xEE {
            mbr.fill(0);
            mbr[446 + 1..446 + 4].copy_from_slice(&[0x00, 0x02, 0x00]);
            mbr[446 + 4] = 0xEE;
            mbr[446 + 5..446 + 8].copy_from_slice(&[0xFF; 3]);
            mbr[446 + 8..446 + 12].copy_from_slice(&1u32.to_le_bytes());
            mbr[510..512].copy_from_slice(&[0x55, 0xAA]);
        }
        mbr[446 + 12..446 + 16].copy_from_slice(&((total - 1).min(u32::MAX as u64) as u32).to_le_bytes());
        write_at(file, 0, &mbr)?;
        write_at(file, primary_entries * SECTOR, &self.entries)?;
        write_at(file, SECTOR, &self.header_for(1, total - 1, primary_entries, total))?;
        write_at(file, backup_entries * SECTOR, &self.entries)?;
        write_at(file, (total - 1) * SECTOR, &self.header_for(total - 1, 1, backup_entries, total))
    }

    /// Check the backup copy at the end of a disk of `total` sectors
    /// against this (primary) one.
    pub fn check_backup(&self, file: &mut File, total: u64) -> Result<(), String> {
        let mut sector = vec![0u8; SECTOR as usize];
        read_at(file, (total - 1) * SECTOR, &mut sector)?;
        let backup_entries = total - 1 - self.entry_sectors();
        let expected = self.header_for(total - 1, 1, backup_entries, total);
        if sector[..expected.len()] != expected[..] {
            return Err("the backup GPT header is not the primary's".into());
        }
        let mut entries = vec![0u8; self.entries.len()];
        read_at(file, backup_entries * SECTOR, &mut entries)?;
        if entries != self.entries {
            return Err("the backup GPT entries are not the primary's".into());
        }
        if u64_at(&self.header, 32) != total - 1 {
            return Err("the primary GPT header does not point at the backup".into());
        }
        Ok(())
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A file `name` in the test process's own folder,
    /// `$TMPDIR/otw-disk-tests-PID`, removed as the process exits (#190).
    pub fn scratch(name: &str) -> std::path::PathBuf {
        static DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
        extern "C" fn remove() {
            if let Some(dir) = DIR.get() {
                let _ = std::fs::remove_dir_all(dir);
            }
        }
        DIR.get_or_init(|| {
            let dir = std::env::temp_dir().join(format!("otw-disk-tests-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            extern "C" {
                fn atexit(callback: extern "C" fn()) -> std::os::raw::c_int;
            }
            // SAFETY: the C library's atexit; `remove` does not unwind.
            unsafe { atexit(remove) };
            dir
        })
        .join(name)
    }

    #[test]
    fn a_table_written_reads_back_with_its_backup_at_the_end() {
        let path = scratch("gpt.img");
        let mut file = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        file.set_len(8192 * SECTOR).unwrap();
        let gpt = Gpt::new(&[("OTW", 2048, 4095), ("OTW-C", 4096, 6143)]);
        gpt.write(&mut file, 8192).unwrap();
        let read = Gpt::read(&mut file).unwrap();
        assert_eq!(read.find("OTW-C").unwrap(), Partition { index: 1, name: "OTW-C".into(), first: 4096, last: 6143 });
        read.check_backup(&mut file, 8192).unwrap();
        // Grown: the backup moves to the new end, the partition grows.
        file.set_len(10240 * SECTOR).unwrap();
        let mut grown = read.clone();
        grown.set_last(1, 8191);
        grown.write(&mut file, 10240).unwrap();
        let again = Gpt::read(&mut file).unwrap();
        assert_eq!(again.find("OTW-C").unwrap().last, 8191);
        assert_eq!(again.find("OTW").unwrap().last, 4095);
        again.check_backup(&mut file, 10240).unwrap();
        assert_eq!(again.last_usable(10240), 10240 - 34);
        // The protective MBR covers the disk.
        let mut mbr = [0u8; 512];
        read_at(&mut file, 0, &mut mbr).unwrap();
        assert_eq!(u32_at(&mbr, 446 + 12), 10239);
        // A changed entry no longer matches its checksum.
        write_at(&mut file, 2 * SECTOR + 128 + 40, &[1]).unwrap();
        assert!(Gpt::read(&mut file).unwrap_err().contains("entries' checksum"));
        std::fs::remove_file(path).ok();
    }
}
