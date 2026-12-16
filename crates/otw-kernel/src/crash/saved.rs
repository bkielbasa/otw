//! The crash report kept on the EFI system partition across a restart
//! (#28).
//!
//! A stopped kernel cannot be trusted to change a file system: its FAT
//! code, heap and locks may be what broke. So at start the kernel makes
//! sure `EFI\OTW\CRASH.BIN` exists at a fixed size and notes which disk
//! sectors hold it ([`extents_to_sectors`]); when it stops, it writes
//! the report straight into those sectors with the disk driver alone (as
//! Windows writes its dump into the page file's blocks, mapped ahead).
//! The next start finds the report there ([`decode`]), copies it to
//! `CRASH.TXT` with the file system working again, offers to show it, and
//! marks it shown ([`mark_shown`]).
//!
//! The file: a 32-byte header (`OTWCRASH`, format, state, length, an
//! FNV-1a checksum of the text), then the text (UTF-8), cut to fit.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// Where the report goes on the EFI system partition, and its size.
pub const BIN_PATH: &str = "EFI/OTW/CRASH.BIN";
pub const TEXT_PATH: &str = "EFI/OTW/CRASH.TXT";
pub const SIZE: usize = 64 * 1024;

const MAGIC: &[u8; 8] = b"OTWCRASH";
const FORMAT: u32 = 1;
pub const HEADER: usize = 32;

/// A report written when the kernel stopped, not yet shown.
pub const NEW: u32 = 1;
/// Shown at a start since.
pub const SHOWN: u32 = 2;

/// What [`decode`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub state: u32,
    pub text: String,
}

/// FNV-1a, 32 bits.
fn checksum(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811C_9DC5u32, |hash, &b| (hash ^ b as u32).wrapping_mul(0x0100_0193))
}

/// Into `out` (the whole file, `SIZE` or less; its length is the limit):
/// the header and as much of `text` as fits, cut at a character with a
/// note that it was. Returns the bytes used (to write whole sectors).
/// Allocates nothing: it runs in the stopped kernel.
pub fn encode(text: &str, state: u32, out: &mut [u8]) -> usize {
    const CUT: &str = "\n[the report was cut here: it was too long]\n";
    let room = out.len().saturating_sub(HEADER);
    let length = if text.len() <= room {
        out[HEADER..HEADER + text.len()].copy_from_slice(text.as_bytes());
        text.len()
    } else {
        let mut end = room.saturating_sub(CUT.len());
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        out[HEADER..HEADER + end].copy_from_slice(&text.as_bytes()[..end]);
        out[HEADER + end..HEADER + end + CUT.len()].copy_from_slice(CUT.as_bytes());
        end + CUT.len()
    };
    let sum = checksum(&out[HEADER..HEADER + length]);
    out[0..8].copy_from_slice(MAGIC);
    out[8..12].copy_from_slice(&FORMAT.to_le_bytes());
    out[12..16].copy_from_slice(&state.to_le_bytes());
    out[16..20].copy_from_slice(&(length as u32).to_le_bytes());
    out[20..24].copy_from_slice(&sum.to_le_bytes());
    out[24..32].fill(0);
    HEADER + length
}

/// The report in a file's bytes, if a whole one is there.
pub fn decode(bytes: &[u8]) -> Option<Saved> {
    if bytes.len() < HEADER || &bytes[0..8] != MAGIC {
        return None;
    }
    let u32_at = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
    if u32_at(8) != FORMAT {
        return None;
    }
    let length = u32_at(16) as usize;
    let text = bytes.get(HEADER..HEADER + length)?;
    if checksum(text) != u32_at(20) {
        return None;
    }
    Some(Saved { state: u32_at(12), text: String::from_utf8_lossy(text).into_owned() })
}

/// The file's first sector with the report marked shown.
pub fn mark_shown(first_sector: &mut [u8]) {
    if first_sector.len() >= HEADER && &first_sector[0..8] == MAGIC {
        first_sector[12..16].copy_from_slice(&SHOWN.to_le_bytes());
    }
}

/// The disk sectors (LBAs) holding a file, in order: `extents` are its
/// pieces as (byte offset in the partition, bytes), the partition starts
/// at `first_lba`, sectors are `sector_size` bytes. `None` when a piece is
/// not on whole sectors.
pub fn extents_to_sectors(extents: &[(u64, u64)], first_lba: u64, sector_size: u64) -> Option<Vec<u64>> {
    let mut sectors = Vec::new();
    for &(offset, length) in extents {
        if offset % sector_size != 0 || length % sector_size != 0 {
            return None;
        }
        let first = first_lba + offset / sector_size;
        sectors.extend(first..first + length / sector_size);
    }
    Some(sectors)
}

/// Runs of consecutive sectors in `sectors`, as (first, count), for writes
/// of several sectors at once.
pub fn runs(sectors: &[u64]) -> Vec<(u64, usize)> {
    let mut runs: Vec<(u64, usize)> = Vec::new();
    for &sector in sectors {
        match runs.last_mut() {
            Some((first, count)) if *first + *count as u64 == sector => *count += 1,
            _ => runs.push((sector, 1)),
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_comes_back_as_written() {
        let mut file = vec![0u8; SIZE];
        let used = encode("OTW has stopped.\nReason: page fault", NEW, &mut file);
        assert_eq!(used, HEADER + 35);
        assert_eq!(decode(&file), Some(Saved { state: NEW, text: String::from("OTW has stopped.\nReason: page fault") }));
    }

    #[test]
    fn a_report_too_long_is_cut_at_a_character_and_says_so() {
        let mut file = vec![0u8; 200];
        let text = "é".repeat(400);
        let used = encode(&text, NEW, &mut file);
        assert!(used <= 200);
        let saved = decode(&file).unwrap();
        assert!(saved.text.starts_with("éé"));
        assert!(saved.text.ends_with("[the report was cut here: it was too long]\n"));
        assert!(!saved.text.contains('\u{FFFD}'));
    }

    #[test]
    fn an_empty_damaged_or_foreign_file_has_no_report() {
        assert_eq!(decode(&[0u8; SIZE]), None);
        assert_eq!(decode(b"OTWCRASH"), None);
        let mut file = vec![0u8; 512];
        encode("the reason", NEW, &mut file);
        file[HEADER + 2] ^= 1;
        assert_eq!(decode(&file), None, "the checksum");
        let mut file = vec![0u8; 512];
        encode("the reason", NEW, &mut file);
        file[8] = 9;
        assert_eq!(decode(&file), None, "another format");
        let mut file = vec![0u8; 512];
        encode("the reason", NEW, &mut file);
        file[16] = 0xFF;
        assert_eq!(decode(&file), None, "a length past the end");
    }

    #[test]
    fn a_report_shown_stays_readable_and_is_not_new() {
        let mut file = vec![0u8; 512];
        encode("the reason", NEW, &mut file);
        mark_shown(&mut file[..512]);
        assert_eq!(decode(&file).unwrap().state, SHOWN);
        assert_eq!(decode(&file).unwrap().text, "the reason");
        let mut other = vec![7u8; 512];
        mark_shown(&mut other);
        assert_eq!(other, vec![7u8; 512], "not a report: left alone");
    }

    #[test]
    fn a_file_s_clusters_become_disk_sectors() {
        // Two clusters of 4 KiB: one at 1 MiB in the partition, one at 2 MiB.
        let sectors = extents_to_sectors(&[(1 << 20, 4096), (2 << 20, 4096)], 2048, 512).unwrap();
        assert_eq!(sectors.len(), 16);
        assert_eq!(sectors[0], 2048 + 2048);
        assert_eq!(sectors[8], 2048 + 4096);
        assert_eq!(runs(&sectors), vec![(4096, 8), (6144, 8)]);
        assert_eq!(extents_to_sectors(&[(100, 512)], 0, 512), None);
        assert_eq!(runs(&[5, 6, 7, 9]), vec![(5, 3), (9, 1)]);
    }
}
