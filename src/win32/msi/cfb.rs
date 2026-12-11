//! OLE compound files (structured storage), read-only: the container of
//! Windows Installer packages. A file of sectors chained by a FAT, a
//! directory of storages and streams kept as red-black trees, and small
//! streams in a mini stream of their own (chained by the mini FAT).
//! Version 3 (512-byte sectors) and 4 (4096-byte) files.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

const SIGNATURE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const END_OF_CHAIN: u32 = 0xFFFF_FFFE;
const FREE: u32 = 0xFFFF_FFFF;
const NO_STREAM: u32 = 0xFFFF_FFFF;

/// A directory entry's type.
pub const STORAGE: u8 = 1;
pub const STREAM: u8 = 2;
pub const ROOT: u8 = 5;

#[derive(Clone, Debug)]
pub struct Entry {
    /// The name as stored (UTF-16 units).
    pub name: Vec<u16>,
    pub kind: u8,
    left: u32,
    right: u32,
    child: u32,
    pub clsid: [u8; 16],
    start: u32,
    pub size: u64,
}

/// A compound file in memory.
#[derive(Debug)]
pub struct Cfb {
    data: Vec<u8>,
    sector_size: usize,
    mini_size: usize,
    cutoff: u64,
    fat: Vec<u32>,
    mini_fat: Vec<u32>,
    mini_stream: Vec<u8>,
    pub entries: Vec<Entry>,
}

fn u16_at(data: &[u8], at: usize) -> u16 {
    data.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    data.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

impl Cfb {
    pub fn parse(data: Vec<u8>) -> Result<Self, String> {
        if data.get(0..8) != Some(&SIGNATURE) {
            return Err("not a compound file".into());
        }
        let shift = u16_at(&data, 0x1E);
        if shift != 9 && shift != 12 {
            return Err(format!("sector shift {shift}"));
        }
        let sector_size = 1usize << shift;
        let mini_size = 1usize << u16_at(&data, 0x20).min(12);
        let fat_sectors = u32_at(&data, 0x2C) as usize;
        let directory_start = u32_at(&data, 0x30);
        let cutoff = u32_at(&data, 0x38) as u64;
        let mini_fat_start = u32_at(&data, 0x3C);
        let mut difat_sector = u32_at(&data, 0x44);
        let mut file = Cfb {
            data,
            sector_size,
            mini_size,
            cutoff,
            fat: Vec::new(),
            mini_fat: Vec::new(),
            mini_stream: Vec::new(),
            entries: Vec::new(),
        };
        // The FAT's sectors: 109 in the header, the rest in DIFAT sectors.
        // No more of them than the file has sectors, nor DIFAT sectors: a
        // header of 12 KiB that said 4 Gi FAT sectors, or a DIFAT sector
        // that named itself, grew the FAT by gigabytes (#352).
        let sectors = file.sectors();
        if fat_sectors > sectors {
            return Err(format!("{fat_sectors} FAT sectors in a file of {sectors}"));
        }
        let mut fat_list: Vec<u32> = (0..109).map(|i| u32_at(&file.data, 0x4C + i * 4)).collect();
        let per = sector_size / 4;
        let mut guard = 0;
        while difat_sector < 0xFFFF_FFFA && fat_list.len() < fat_sectors + 109 {
            if guard >= sectors {
                return Err("the DIFAT loops".into());
            }
            let at = file.offset(difat_sector).ok_or("bad DIFAT sector")?;
            for i in 0..per - 1 {
                fat_list.push(u32_at(&file.data, at + i * 4));
            }
            difat_sector = u32_at(&file.data, at + (per - 1) * 4);
            guard += 1;
        }
        for &sector in fat_list.iter().take(fat_sectors) {
            let at = file.offset(sector).ok_or("bad FAT sector")?;
            for i in 0..per {
                file.fat.push(u32_at(&file.data, at + i * 4));
            }
        }
        let directory = file.chain(directory_start, None)?;
        for record in directory.chunks_exact(128) {
            let length = (u16_at(record, 64) as usize / 2).saturating_sub(1).min(31);
            let name = (0..length).map(|i| u16_at(record, i * 2)).collect();
            let mut clsid = [0u8; 16];
            clsid.copy_from_slice(&record[80..96]);
            let size = if sector_size == 512 { u32_at(record, 120) as u64 } else { u32_at(record, 120) as u64 | (u32_at(record, 124) as u64) << 32 };
            file.entries.push(Entry {
                name,
                kind: record[66],
                left: u32_at(record, 68),
                right: u32_at(record, 72),
                child: u32_at(record, 76),
                clsid,
                start: u32_at(record, 116),
                size,
            });
        }
        if file.entries.first().map(|e| e.kind) != Some(ROOT) {
            return Err("no root storage".into());
        }
        let mini_fat = file.chain(mini_fat_start, None).unwrap_or_default();
        file.mini_fat = mini_fat.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        let root = file.entries[0].clone();
        file.mini_stream = file.chain(root.start, Some(root.size))?;
        Ok(file)
    }

    /// The sectors the file holds after its header.
    fn sectors(&self) -> usize {
        (self.data.len() / self.sector_size).saturating_sub(1)
    }

    fn offset(&self, sector: u32) -> Option<usize> {
        let at = (sector as usize + 1).checked_mul(self.sector_size)?;
        (at < self.data.len()).then_some(at)
    }

    /// The bytes of a chain of sectors, cut to `size`.
    fn chain(&self, start: u32, size: Option<u64>) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        let mut sector = start;
        // (A chain has no more sectors than the file: one that loops is
        // found before it is many times the file, #352.)
        let limit = self.fat.len().min(self.sectors()) + 1;
        let mut steps = 0;
        while sector != END_OF_CHAIN && sector != FREE {
            if size.is_some_and(|s| out.len() as u64 >= s) {
                break;
            }
            let at = self.offset(sector).ok_or("sector outside the file")?;
            let end = (at + self.sector_size).min(self.data.len());
            out.extend_from_slice(&self.data[at..end]);
            sector = *self.fat.get(sector as usize).ok_or("sector outside the FAT")?;
            steps += 1;
            if steps > limit {
                return Err("a sector chain loops".into());
            }
        }
        if let Some(size) = size {
            if (out.len() as u64) < size {
                return Err("a stream is cut short".into());
            }
            out.truncate(size as usize);
        }
        Ok(out)
    }

    fn mini_chain(&self, start: u32, size: u64) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        let mut sector = start;
        let mut steps = 0;
        while sector != END_OF_CHAIN && (out.len() as u64) < size {
            let at = sector as usize * self.mini_size;
            let bytes = self.mini_stream.get(at..at + self.mini_size).ok_or("mini sector outside the mini stream")?;
            out.extend_from_slice(bytes);
            sector = *self.mini_fat.get(sector as usize).ok_or("mini sector outside the mini FAT")?;
            steps += 1;
            if steps > self.mini_fat.len().min(self.mini_stream.len() / self.mini_size) + 1 {
                return Err("a mini sector chain loops".into());
            }
        }
        if (out.len() as u64) < size {
            return Err("a stream is cut short".into());
        }
        out.truncate(size as usize);
        Ok(out)
    }

    /// The contents of the stream at directory entry `index`.
    pub fn read(&self, index: usize) -> Result<Vec<u8>, String> {
        let entry = self.entries.get(index).ok_or("no such entry")?;
        if entry.kind != STREAM {
            return Err("not a stream".into());
        }
        if entry.size < self.cutoff {
            self.mini_chain(entry.start, entry.size)
        } else {
            self.chain(entry.start, Some(entry.size))
        }
    }

    /// The entries in a storage (0: the root), in tree order.
    pub fn children(&self, storage: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut stack = Vec::new();
        let mut node = self.entries.get(storage).map_or(NO_STREAM, |e| e.child);
        // In-order walk of the red-black tree.
        while node != NO_STREAM || !stack.is_empty() {
            while node != NO_STREAM && (node as usize) < self.entries.len() && stack.len() < self.entries.len() {
                stack.push(node);
                node = self.entries[node as usize].left;
            }
            let Some(top) = stack.pop() else { break };
            out.push(top as usize);
            node = self.entries[top as usize].right;
            if out.len() > self.entries.len() {
                break;
            }
        }
        out
    }

    /// A stream of the root storage, by its stored name.
    pub fn stream(&self, name: &[u16]) -> Option<Vec<u8>> {
        let index = self.children(0).into_iter().find(|&i| self.entries[i].kind == STREAM && self.entries[i].name == name)?;
        self.read(index).ok()
    }
}

/// A compound file with the given root streams (tests, and packages OTW
/// makes): version 3, small streams in the mini stream.
pub fn build(streams: &[(Vec<u16>, Vec<u8>)]) -> Vec<u8> {
    const SECTOR: usize = 512;
    const MINI: usize = 64;
    let mut sectors: Vec<Vec<u8>> = Vec::new();
    let mut fat: Vec<u32> = Vec::new();
    // Put `bytes` in new sectors; their first sector.
    fn place(sectors: &mut Vec<Vec<u8>>, fat: &mut Vec<u32>, bytes: &[u8]) -> u32 {
        if bytes.is_empty() {
            return END_OF_CHAIN;
        }
        let first = sectors.len() as u32;
        let count = bytes.len().div_ceil(SECTOR);
        for i in 0..count {
            let mut sector = bytes[i * SECTOR..((i + 1) * SECTOR).min(bytes.len())].to_vec();
            sector.resize(SECTOR, 0);
            sectors.push(sector);
            fat.push(if i + 1 == count { END_OF_CHAIN } else { first + i as u32 + 1 });
        }
        first
    }
    let mut mini_stream = Vec::new();
    let mut mini_fat: Vec<u32> = Vec::new();
    let mut starts = Vec::new();
    for (_, data) in streams {
        if data.len() < 4096 {
            let first = (mini_stream.len() / MINI) as u32;
            let count = data.len().div_ceil(MINI);
            for i in 0..count {
                mini_fat.push(if i + 1 == count { END_OF_CHAIN } else { first + i as u32 + 1 });
            }
            mini_stream.extend_from_slice(data);
            mini_stream.resize(mini_stream.len().div_ceil(MINI) * MINI, 0);
            starts.push(if data.is_empty() { END_OF_CHAIN } else { first });
        } else {
            starts.push(place(&mut sectors, &mut fat, data));
        }
    }
    let mini_start = place(&mut sectors, &mut fat, &mini_stream);
    let mini_fat_bytes: Vec<u8> = mini_fat.iter().flat_map(|v| v.to_le_bytes()).collect();
    let mini_fat_start = place(&mut sectors, &mut fat, &mini_fat_bytes);
    // The directory: the root, then the streams as a right-leaning list
    // (a valid, if unbalanced, tree; all black).
    let mut directory = Vec::new();
    let mut record = |name: &[u16], kind: u8, right: u32, child: u32, start: u32, size: u32| {
        let mut r = vec![0u8; 128];
        for (i, unit) in name.iter().take(31).enumerate() {
            r[i * 2..i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
        }
        r[64..66].copy_from_slice(&((name.len().min(31) as u16 + 1) * 2).to_le_bytes());
        r[66] = kind;
        r[67] = 1;
        r[68..72].copy_from_slice(&NO_STREAM.to_le_bytes());
        r[72..76].copy_from_slice(&right.to_le_bytes());
        r[76..80].copy_from_slice(&child.to_le_bytes());
        r[116..120].copy_from_slice(&start.to_le_bytes());
        r[120..124].copy_from_slice(&size.to_le_bytes());
        directory.extend_from_slice(&r);
    };
    let root_name: Vec<u16> = "Root Entry".encode_utf16().collect();
    record(&root_name, ROOT, NO_STREAM, if streams.is_empty() { NO_STREAM } else { 1 }, mini_start, mini_stream.len() as u32);
    for (index, (name, data)) in streams.iter().enumerate() {
        let right = if index + 1 < streams.len() { index as u32 + 2 } else { NO_STREAM };
        record(name, STREAM, right, NO_STREAM, starts[index], data.len() as u32);
    }
    let directory_start = place(&mut sectors, &mut fat, &directory);
    // The FAT itself, in sectors marked as FAT sectors (0xFFFFFFFD).
    let mut fat_count = 1;
    while (fat.len() + fat_count) > fat_count * SECTOR / 4 {
        fat_count += 1;
    }
    let fat_first = sectors.len() as u32;
    for _ in 0..fat_count {
        fat.push(0xFFFF_FFFD);
        sectors.push(Vec::new());
    }
    let mut fat_bytes: Vec<u8> = fat.iter().flat_map(|v| v.to_le_bytes()).collect();
    fat_bytes.resize(fat_count * SECTOR, 0xFF);
    for i in 0..fat_count {
        sectors[fat_first as usize + i] = fat_bytes[i * SECTOR..(i + 1) * SECTOR].to_vec();
    }
    let mut header = vec![0u8; SECTOR];
    header[0..8].copy_from_slice(&SIGNATURE);
    header[0x18..0x1A].copy_from_slice(&0x3Eu16.to_le_bytes());
    header[0x1A..0x1C].copy_from_slice(&3u16.to_le_bytes());
    header[0x1C..0x1E].copy_from_slice(&0xFFFEu16.to_le_bytes());
    header[0x1E..0x20].copy_from_slice(&9u16.to_le_bytes());
    header[0x20..0x22].copy_from_slice(&6u16.to_le_bytes());
    header[0x2C..0x30].copy_from_slice(&(fat_count as u32).to_le_bytes());
    header[0x30..0x34].copy_from_slice(&directory_start.to_le_bytes());
    header[0x38..0x3C].copy_from_slice(&4096u32.to_le_bytes());
    header[0x3C..0x40].copy_from_slice(&mini_fat_start.to_le_bytes());
    header[0x40..0x44].copy_from_slice(&(mini_fat.len().div_ceil(SECTOR / 4) as u32).to_le_bytes());
    header[0x44..0x48].copy_from_slice(&END_OF_CHAIN.to_le_bytes());
    for i in 0..109 {
        let value = if i < fat_count { fat_first + i as u32 } else { FREE };
        header[0x4C + i * 4..0x50 + i * 4].copy_from_slice(&value.to_le_bytes());
    }
    let mut file = header;
    for sector in sectors {
        file.extend_from_slice(&sector);
    }
    file
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn name(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn reads_small_and_large_streams() {
        let small = b"a small stream".to_vec();
        let large: Vec<u8> = (0..10_000u32).map(|i| (i * 7) as u8).collect();
        let file = build(&[(name("small"), small.clone()), (name("large"), large.clone()), (name("empty"), Vec::new())]);
        let cfb = Cfb::parse(file).unwrap();
        assert_eq!(cfb.stream(&name("small")).unwrap(), small);
        assert_eq!(cfb.stream(&name("large")).unwrap(), large);
        assert_eq!(cfb.stream(&name("empty")).unwrap(), Vec::<u8>::new());
        assert!(cfb.stream(&name("missing")).is_none());
        let names: Vec<String> = cfb.children(0).iter().map(|&i| String::from_utf16_lossy(&cfb.entries[i].name)).collect();
        assert_eq!(names, ["small", "large", "empty"]);
    }

    #[test]
    fn rejects_what_is_not_a_compound_file() {
        assert!(Cfb::parse(b"MZ not one".to_vec()).is_err());
        // Cut short: the stream cannot be read whole.
        let mut file = build(&[(name("x"), vec![7; 5000])]);
        file.truncate(1024);
        let cfb = Cfb::parse(file);
        assert!(cfb.is_err() || cfb.unwrap().stream(&name("x")).is_none());
    }

    #[test]
    fn a_fat_or_difat_larger_than_the_file_is_refused() {
        // #352: a header that says 4 Gi FAT sectors.
        let good = build(&[(name("x"), vec![7; 5000])]);
        assert!(Cfb::parse(good.clone()).is_ok());
        let mut file = good.clone();
        file[0x2C..0x30].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Cfb::parse(file).is_err());
        // A FAT of as many sectors as the file has, its sectors in a DIFAT
        // sector that names itself: read twice at most, not 65536 times.
        let mut file = good;
        file.resize(512 * 300, 0);
        file[0x2C..0x30].copy_from_slice(&250u32.to_le_bytes());
        file[0x44..0x48].copy_from_slice(&1u32.to_le_bytes());
        file[1024..1024 + 508].fill(0xFE);
        file[1024 + 508..1024 + 512].copy_from_slice(&1u32.to_le_bytes());
        assert!(Cfb::parse(file).is_err());
    }
}
