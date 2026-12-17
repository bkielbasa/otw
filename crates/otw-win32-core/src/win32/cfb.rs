//! OLE compound files (structured storage, [MS-CFB]): the container of
//! Windows Installer packages, and what ole32's storages on files and on
//! lock bytes keep their streams in (#674). A file of sectors chained by a
//! FAT, a directory of storages and streams kept as red-black trees, and
//! small streams in a mini stream of their own (chained by the mini FAT).
//! Read: version 3 (512-byte sectors) and 4 (4096-byte) files; written:
//! version 3, each storage's entries a balanced red-black tree in the
//! order Windows looks names up in.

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
    /// Red in its storage's tree (else black).
    pub red: bool,
    left: u32,
    right: u32,
    child: u32,
    pub clsid: [u8; 16],
    /// A storage's user-defined flags (IStorage::SetStateBits).
    pub state_bits: u32,
    /// A storage's creation and modification times (FILETIMEs; 0 for
    /// none, and always for a stream).
    pub ctime: u64,
    pub mtime: u64,
    start: u32,
    pub size: u64,
}

impl Entry {
    /// What a storage keeps beside its name and children.
    pub fn meta(&self) -> Meta {
        Meta { clsid: self.clsid, state_bits: self.state_bits, ctime: self.ctime, mtime: self.mtime }
    }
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
                red: record[67] == 0,
                left: u32_at(record, 68),
                right: u32_at(record, 72),
                child: u32_at(record, 76),
                clsid,
                state_bits: u32_at(record, 96),
                ctime: u32_at(record, 100) as u64 | (u32_at(record, 104) as u64) << 32,
                mtime: u32_at(record, 108) as u64 | (u32_at(record, 112) as u64) << 32,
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

/// What a storage keeps beside its name and what it holds: its CLSID,
/// state bits and creation and modification times (FILETIMEs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    pub clsid: [u8; 16],
    pub state_bits: u32,
    pub ctime: u64,
    pub mtime: u64,
}

impl Meta {
    /// A storage of CLSID `clsid`, no state bits or times.
    pub fn class(clsid: [u8; 16]) -> Self {
        Meta { clsid, ..Meta::default() }
    }
}

/// An entry of a compound file to build: a stream, or a storage (its
/// CLSID, state bits and times) and what it holds.
pub enum Node {
    Stream(Vec<u16>, Vec<u8>),
    Storage(Vec<u16>, Meta, Vec<Node>),
}

impl Node {
    /// Its name as stored.
    pub fn name(&self) -> &[u16] {
        match self {
            Node::Stream(name, _) | Node::Storage(name, _, _) => name,
        }
    }
}

/// How a storage's entries are ordered in its tree ([MS-CFB] 2.6.4): a
/// shorter name first, then by each UTF-16 unit made upper case.
pub fn compare_names(a: &[u16], b: &[u16]) -> core::cmp::Ordering {
    fn upper(unit: u16) -> u16 {
        let Some(c) = char::from_u32(u32::from(unit)) else { return unit };
        let mut upper = c.to_uppercase();
        match (upper.next(), upper.next()) {
            (Some(u), None) if (u as u32) < 0x1_0000 => u as u32 as u16,
            _ => unit,
        }
    }
    a.len().cmp(&b.len()).then_with(|| a.iter().map(|&u| upper(u)).cmp(b.iter().map(|&u| upper(u))))
}

/// A compound file with the given root streams (tests, and packages OTW
/// makes): version 3, small streams in the mini stream.
pub fn build(streams: &[(Vec<u16>, Vec<u8>)]) -> Vec<u8> {
    let nodes: Vec<Node> = streams.iter().map(|(name, data)| Node::Stream(name.clone(), data.clone())).collect();
    build_tree(&nodes, [0; 16])
}

/// A compound file of `nodes` under a root of CLSID `clsid`: streams and
/// storages of streams (#482: a package's embedded transforms are
/// storages).
pub fn build_tree(nodes: &[Node], clsid: [u8; 16]) -> Vec<u8> {
    build_tree_with(nodes, Meta::class(clsid))
}

/// A compound file of `nodes` under a root of `root`'s CLSID, state bits
/// and modification time (a root's creation time is always 0, [MS-CFB]
/// 2.6.3: Windows keeps it on the file).
pub fn build_tree_with(nodes: &[Node], root: Meta) -> Vec<u8> {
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
    /// A directory entry to write.
    struct Flat<'a> {
        name: &'a [u16],
        kind: u8,
        meta: Meta,
        data: &'a [u8],
        left: u32,
        right: u32,
        child: u32,
        start: u32,
        red: bool,
    }
    // The siblings `lo..hi` (sorted, from `first`) as a balanced tree, its
    // root: the middle one, and each half below it. Levels above `full`
    // are complete and black; the last, partly filled one is red. So
    // each path has as many black entries, no red one a red child: a
    // red-black tree, as [MS-CFB] asks.
    fn balance(flat: &mut [Flat], first: usize, lo: usize, hi: usize, depth: u32, full: u32) -> u32 {
        if lo >= hi {
            return NO_STREAM;
        }
        let mid = lo + (hi - lo) / 2;
        let left = balance(flat, first, lo, mid, depth + 1, full);
        let right = balance(flat, first, mid + 1, hi, depth + 1, full);
        let entry = &mut flat[first + mid];
        entry.left = left;
        entry.right = right;
        entry.red = depth >= full;
        (first + mid) as u32
    }
    // The entries: the root, then each storage's children next to each
    // other, sorted as Windows compares names (a name is found by walking
    // the tree), before their own children.
    fn flatten<'a>(nodes: &'a [Node], flat: &mut Vec<Flat<'a>>) -> u32 {
        if nodes.is_empty() {
            return NO_STREAM;
        }
        let mut sorted: Vec<&Node> = nodes.iter().collect();
        sorted.sort_by(|a, b| compare_names(a.name(), b.name()));
        let first = flat.len();
        for node in &sorted {
            let (name, kind, meta, data): (&[u16], u8, Meta, &[u8]) = match node {
                Node::Stream(name, data) => (name, STREAM, Meta::default(), data),
                Node::Storage(name, meta, _) => (name, STORAGE, *meta, &[]),
            };
            flat.push(Flat { name, kind, meta, data, left: NO_STREAM, right: NO_STREAM, child: NO_STREAM, start: END_OF_CHAIN, red: false });
        }
        let full = (sorted.len() + 1).ilog2();
        let root = balance(flat, first, 0, sorted.len(), 0, full);
        for (i, node) in sorted.iter().enumerate() {
            if let Node::Storage(_, _, children) = node {
                let child = flatten(children, flat);
                flat[first + i].child = child;
            }
        }
        root
    }
    let root_name: Vec<u16> = "Root Entry".encode_utf16().collect();
    let root = Meta { ctime: 0, ..root };
    let mut flat = vec![Flat { name: &root_name, kind: ROOT, meta: root, data: &[], left: NO_STREAM, right: NO_STREAM, child: NO_STREAM, start: END_OF_CHAIN, red: false }];
    flat[0].child = flatten(nodes, &mut flat);
    let mut mini_stream = Vec::new();
    let mut mini_fat: Vec<u32> = Vec::new();
    for entry in flat.iter_mut().filter(|e| e.kind == STREAM) {
        let data = entry.data;
        if data.len() < 4096 {
            let first = (mini_stream.len() / MINI) as u32;
            let count = data.len().div_ceil(MINI);
            for i in 0..count {
                mini_fat.push(if i + 1 == count { END_OF_CHAIN } else { first + i as u32 + 1 });
            }
            mini_stream.extend_from_slice(data);
            mini_stream.resize(mini_stream.len().div_ceil(MINI) * MINI, 0);
            entry.start = if data.is_empty() { END_OF_CHAIN } else { first };
        } else {
            entry.start = place(&mut sectors, &mut fat, data);
        }
    }
    let mini_start = place(&mut sectors, &mut fat, &mini_stream);
    let mini_fat_bytes: Vec<u8> = mini_fat.iter().flat_map(|v| v.to_le_bytes()).collect();
    let mini_fat_start = place(&mut sectors, &mut fat, &mini_fat_bytes);
    let mut directory = Vec::new();
    for entry in &flat {
        let mut r = vec![0u8; 128];
        for (i, unit) in entry.name.iter().take(31).enumerate() {
            r[i * 2..i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
        }
        r[64..66].copy_from_slice(&((entry.name.len().min(31) as u16 + 1) * 2).to_le_bytes());
        r[66] = entry.kind;
        r[67] = u8::from(!entry.red);
        r[68..72].copy_from_slice(&entry.left.to_le_bytes());
        r[72..76].copy_from_slice(&entry.right.to_le_bytes());
        r[76..80].copy_from_slice(&entry.child.to_le_bytes());
        r[80..96].copy_from_slice(&entry.meta.clsid);
        r[96..100].copy_from_slice(&entry.meta.state_bits.to_le_bytes());
        r[100..108].copy_from_slice(&entry.meta.ctime.to_le_bytes());
        r[108..116].copy_from_slice(&entry.meta.mtime.to_le_bytes());
        let (start, size) = match entry.kind {
            ROOT => (mini_start, mini_stream.len() as u32),
            STREAM => (entry.start, entry.data.len() as u32),
            _ => (0, 0),
        };
        r[116..120].copy_from_slice(&start.to_le_bytes());
        r[120..124].copy_from_slice(&size.to_le_bytes());
        directory.extend_from_slice(&r);
    }
    let directory_start = place(&mut sectors, &mut fat, &directory);
    // The FAT itself, in sectors marked as FAT sectors (0xFFFFFFFD), and
    // past the header's 109 of them, the DIFAT sectors that list the rest
    // (0xFFFFFFFC; 127 each and the next one's number): a package of more
    // than 7 MB (#482, LibreOffice's database cached without its
    // cabinet).
    let per_sector = SECTOR / 4;
    let difat_for = |fat_count: usize| fat_count.saturating_sub(109).div_ceil(per_sector - 1);
    let mut fat_count = 1;
    while fat.len() + fat_count + difat_for(fat_count) > fat_count * per_sector {
        fat_count += 1;
    }
    let difat_count = difat_for(fat_count);
    let fat_first = sectors.len() as u32;
    for _ in 0..fat_count {
        fat.push(0xFFFF_FFFD);
        sectors.push(Vec::new());
    }
    let difat_first = sectors.len() as u32;
    for i in 0..difat_count {
        fat.push(0xFFFF_FFFC);
        let mut sector = vec![0xFFu8; SECTOR];
        for (slot, fat_sector) in (109 + i * (per_sector - 1)..fat_count).take(per_sector - 1).enumerate() {
            sector[slot * 4..slot * 4 + 4].copy_from_slice(&(fat_first + fat_sector as u32).to_le_bytes());
        }
        let next = if i + 1 < difat_count { difat_first + i as u32 + 1 } else { END_OF_CHAIN };
        sector[SECTOR - 4..].copy_from_slice(&next.to_le_bytes());
        sectors.push(sector);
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
    let first_difat = if difat_count > 0 { difat_first } else { END_OF_CHAIN };
    header[0x44..0x48].copy_from_slice(&first_difat.to_le_bytes());
    header[0x48..0x4C].copy_from_slice(&(difat_count as u32).to_le_bytes());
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
        // (In the order Windows compares names: by length, then upper case.)
        assert_eq!(names, ["empty", "large", "small"]);
    }

    /// More than 109 FAT sectors (a file over 7 MB) need DIFAT sectors to
    /// list them (#482: LibreOffice's database, cached).
    #[test]
    fn a_file_of_more_than_seven_megabytes_lists_its_fat_in_difat_sectors() {
        let large: Vec<u8> = (0..20_000_000u32).map(|i| (i % 251) as u8).collect();
        let file = build(&[(name("small"), b"tiny".to_vec()), (name("large"), large.clone())]);
        assert!(u32_at(&file, 0x48) >= 2, "DIFAT sectors: {}", u32_at(&file, 0x48));
        let cfb = Cfb::parse(file).unwrap();
        assert!(cfb.stream(&name("large")).unwrap() == large);
        assert_eq!(cfb.stream(&name("small")).unwrap(), b"tiny");
    }

    /// Storages hold streams of their own (a package's embedded
    /// transforms, #482), and the root keeps its CLSID.
    #[test]
    fn storages_and_their_streams_round_trip() {
        let large = vec![9u8; 6000];
        let tree = [
            Node::Stream(name("top"), b"top".to_vec()),
            Node::Storage(name("1031"), Meta::class([7; 16]), vec![Node::Stream(name("inner"), large.clone()), Node::Stream(name("tiny"), b"t".to_vec())]),
            Node::Stream(name("last"), b"last".to_vec()),
        ];
        let cfb = Cfb::parse(build_tree(&tree, [3; 16])).unwrap();
        assert_eq!(cfb.entries[0].clsid, [3; 16]);
        let root = cfb.children(0);
        let names: Vec<String> = root.iter().map(|&i| String::from_utf16_lossy(&cfb.entries[i].name)).collect();
        assert_eq!(names, ["top", "1031", "last"]);
        let storage = root[1];
        assert_eq!((cfb.entries[storage].kind, cfb.entries[storage].clsid), (STORAGE, [7; 16]));
        let inner = cfb.children(storage);
        assert_eq!(inner.len(), 2);
        // ("tiny" first: the shorter name.)
        assert_eq!(cfb.read(inner[0]).unwrap(), b"t");
        assert!(cfb.read(inner[1]).unwrap() == large);
        assert_eq!(cfb.stream(&name("last")).unwrap(), b"last");
    }

    /// A storage's state bits and creation and modification times are
    /// kept in its directory entry ([MS-CFB] 2.6.3), the root's
    /// modification time too; a root's creation time and a stream's times
    /// are 0 (#684).
    #[test]
    fn state_bits_and_times_are_kept_in_directory_entries() {
        let inner = Meta { clsid: [7; 16], state_bits: 0x8000_0001, ctime: 0x01D0_0000_1234_5678, mtime: 0x01D0_0000_9ABC_DEF0 };
        let root = Meta { clsid: [3; 16], state_bits: 5, ctime: 11, mtime: 0x01DB_0000_0000_0001 };
        let tree = [Node::Storage(name("Inner"), inner, vec![Node::Stream(name("s"), b"x".to_vec())]), Node::Stream(name("top"), b"t".to_vec())];
        let file = build_tree_with(&tree, root);
        // Where Windows and other readers (olefile) look: state bits at
        // 96, times at 100 and 108 of the 128-byte entry.
        let units: Vec<u8> = name("Inner").iter().flat_map(|u| u.to_le_bytes()).collect();
        let at = file.windows(units.len()).position(|w| w == units.as_slice()).unwrap();
        assert_eq!(at % 128, 0, "a directory entry starts with its name");
        assert_eq!(u32_at(&file, at + 96), 0x8000_0001);
        assert_eq!(u32_at(&file, at + 100) as u64 | (u32_at(&file, at + 104) as u64) << 32, inner.ctime);
        assert_eq!(u32_at(&file, at + 108) as u64 | (u32_at(&file, at + 112) as u64) << 32, inner.mtime);
        let cfb = Cfb::parse(file).unwrap();
        assert_eq!(cfb.entries[0].meta(), Meta { ctime: 0, ..root }, "the root's creation time is 0");
        let children = cfb.children(0);
        let storage = children.iter().copied().find(|&i| cfb.entries[i].kind == STORAGE).unwrap();
        assert_eq!(cfb.entries[storage].meta(), inner);
        for &i in children.iter().chain(cfb.children(storage).iter()) {
            if cfb.entries[i].kind == STREAM {
                assert_eq!(cfb.entries[i].meta(), Meta::default(), "a stream has none");
            }
        }
        // build_tree: the CLSID only.
        let cfb = Cfb::parse(build_tree(&[], [9; 16])).unwrap();
        assert_eq!(cfb.entries[0].meta(), Meta::class([9; 16]));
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

    /// Windows finds an entry by walking its storage's tree, comparing
    /// names by length, then upper case ([MS-CFB] 2.6.4): a file OTW
    /// writes keeps each storage's entries a binary search tree in that
    /// order, balanced and coloured as a red-black tree (#674).
    #[test]
    fn each_storage_is_a_red_black_tree_in_windows_name_order() {
        assert_eq!(compare_names(&name("Zz"), &name("aaa")), core::cmp::Ordering::Less, "shorter first");
        assert_eq!(compare_names(&name("abc"), &name("ABD")), core::cmp::Ordering::Less);
        assert_eq!(compare_names(&name("abc"), &name("ABC")), core::cmp::Ordering::Equal);
        assert_eq!(compare_names(&name("\u{e9}"), &name("\u{c9}")), core::cmp::Ordering::Equal, "not ASCII only");
        for count in 0..40usize {
            let nodes: Vec<Node> = (0..count).map(|i| Node::Stream(name(&format!("s{}", (i * 7919) % 1000)), vec![i as u8])).collect();
            let cfb = Cfb::parse(build_tree(&nodes, [0; 16])).unwrap();
            // (Black entries on the way to each empty place: one count.)
            fn check(cfb: &Cfb, node: u32, lo: Option<&[u16]>, hi: Option<&[u16]>, parent_red: bool, seen: &mut usize) -> usize {
                if node == NO_STREAM {
                    return 1;
                }
                let entry = &cfb.entries[node as usize];
                *seen += 1;
                assert!(!(entry.red && parent_red), "a red entry's child is red");
                assert!(lo.is_none_or(|lo| compare_names(lo, &entry.name).is_lt()), "out of order");
                assert!(hi.is_none_or(|hi| compare_names(&entry.name, hi).is_lt()), "out of order");
                let left = check(cfb, entry.left, lo, Some(&entry.name), entry.red, seen);
                let right = check(cfb, entry.right, Some(&entry.name), hi, entry.red, seen);
                assert_eq!(left, right, "as many black entries on each side");
                left + usize::from(!entry.red)
            }
            let mut seen = 0;
            check(&cfb, cfb.entries[0].child, None, None, false, &mut seen);
            assert_eq!(seen, count);
            assert_eq!(cfb.children(0).len(), count);
            for node in &nodes {
                let Node::Stream(stream, data) = node else { unreachable!() };
                assert_eq!(cfb.stream(stream).as_ref(), Some(data));
            }
        }
    }
}
