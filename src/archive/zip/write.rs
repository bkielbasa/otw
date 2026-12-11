//! Writing ZIP files: entries deflated (or stored, when deflate does not
//! make them smaller), UTF-8 names with the flag set, DOS times with an
//! extended timestamp beside them, folders as entries of their own, and
//! Zip64 records when sizes, offsets or the number of entries need them.
//!
//! Each local header is written first and filled in once the entry's data
//! is through (the file is seekable, so no data descriptors). A file whose
//! deflated data comes out no smaller than the file is written again,
//! stored: the caller hands its data over a second time.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::io::{Seek, SeekFrom, Write};

use super::*;
use crate::archive::crc32::Crc32;
use crate::archive::deflate::Deflater;

/// Where a ZIP file is written: seekable, and able to be cut short (a
/// file whose second, stored copy is shorter than its deflated one may be
/// the last thing written).
pub trait Sink: Write + Seek {
    fn truncate(&mut self, length: u64) -> std::io::Result<()>;
}

impl Sink for std::fs::File {
    fn truncate(&mut self, length: u64) -> std::io::Result<()> {
        self.set_len(length)
    }
}

#[cfg(feature = "std")]
impl Sink for std::io::Cursor<Vec<u8>> {
    fn truncate(&mut self, length: u64) -> std::io::Result<()> {
        self.get_mut().truncate(length as usize);
        Ok(())
    }
}

/// Sizes and offsets from here on take Zip64 fields.
const ZIP64_LIMIT: u64 = 0xFFFF_FFFF;
/// MS-DOS attributes.
const ATTRIBUTE_DIRECTORY: u32 = 0x10;
const ATTRIBUTE_ARCHIVE: u32 = 0x20;
/// Made by: MS-DOS/Windows conventions (attributes), version 6.3.
const MADE_BY: u16 = 63;

struct Record {
    name: Vec<u8>,
    flags: u16,
    method: u16,
    dos_time: u32,
    modified: u64,
    crc: u32,
    compressed: u64,
    size: u64,
    offset: u64,
    attributes: u32,
    /// The local header has a Zip64 field for the sizes.
    local_zip64: bool,
}

struct Current {
    record: Record,
    deflater: Option<Box<Deflater>>,
    crc: Crc32,
    data_start: u64,
    /// The data's second pass, stored.
    restored: bool,
}

pub struct ZipWriter<W: Sink> {
    out: W,
    position: u64,
    records: Vec<Record>,
    current: Option<Current>,
    level: u32,
    /// Zip64 fields everywhere, whatever the sizes (for tests and tools).
    pub force_zip64: bool,
    scratch: Vec<u8>,
}

fn name_and_flags(name: &str) -> (Vec<u8>, u16) {
    if name.is_ascii() {
        (name.as_bytes().to_vec(), 0)
    } else {
        (name.as_bytes().to_vec(), FLAG_UTF8)
    }
}

impl<W: Sink> ZipWriter<W> {
    /// A new ZIP file in `out` (at its start), deflating at `level`.
    pub fn new(out: W, level: u32) -> Self {
        Self { out, position: 0, records: Vec::new(), current: None, level, force_zip64: false, scratch: Vec::new() }
    }

    /// Bytes written so far.
    pub fn position(&self) -> u64 {
        self.position
    }

    fn put(&mut self, data: &[u8]) -> std::io::Result<()> {
        self.out.write_all(data)?;
        self.position += data.len() as u64;
        Ok(())
    }

    fn local_header(&mut self, record: &Record) -> std::io::Result<()> {
        let mut extra = Vec::new();
        if record.local_zip64 {
            extra.extend_from_slice(&EXTRA_ZIP64.to_le_bytes());
            extra.extend_from_slice(&16u16.to_le_bytes());
            extra.extend_from_slice(&record.size.to_le_bytes());
            extra.extend_from_slice(&record.compressed.to_le_bytes());
        }
        extra.extend_from_slice(&EXTRA_TIMESTAMP.to_le_bytes());
        extra.extend_from_slice(&5u16.to_le_bytes());
        extra.push(1);
        extra.extend_from_slice(&(record.modified.min(u32::MAX as u64) as u32).to_le_bytes());
        let mut header = Vec::with_capacity(30 + record.name.len() + extra.len());
        header.extend_from_slice(&LOCAL_HEADER.to_le_bytes());
        header.extend_from_slice(&(if record.local_zip64 { 45u16 } else { 20 }).to_le_bytes());
        header.extend_from_slice(&record.flags.to_le_bytes());
        header.extend_from_slice(&record.method.to_le_bytes());
        header.extend_from_slice(&(record.dos_time as u16).to_le_bytes());
        header.extend_from_slice(&((record.dos_time >> 16) as u16).to_le_bytes());
        header.extend_from_slice(&record.crc.to_le_bytes());
        let (compressed, size) = if record.local_zip64 { (ZIP64_LIMIT, ZIP64_LIMIT) } else { (record.compressed, record.size) };
        header.extend_from_slice(&(compressed as u32).to_le_bytes());
        header.extend_from_slice(&(size as u32).to_le_bytes());
        header.extend_from_slice(&(record.name.len() as u16).to_le_bytes());
        header.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        header.extend_from_slice(&record.name);
        header.extend_from_slice(&extra);
        self.put(&header)
    }

    /// A folder (`name` ends with `/`, added if missing).
    pub fn add_directory(&mut self, name: &str, modified: u64) -> Result<(), ZipError> {
        if self.current.is_some() {
            return error("a file is still being written");
        }
        let name = if name.ends_with('/') { name.to_string() } else { format!("{name}/") };
        let (name, flags) = name_and_flags(&name);
        let record = Record {
            name,
            flags,
            method: STORED,
            dos_time: dos_time(modified),
            modified,
            crc: 0,
            compressed: 0,
            size: 0,
            offset: self.position,
            attributes: ATTRIBUTE_DIRECTORY,
            local_zip64: self.force_zip64,
        };
        self.local_header(&record)?;
        self.records.push(record);
        Ok(())
    }

    /// Begin a file; `size` is how long it is expected to be (it decides
    /// whether the local header needs Zip64 fields).
    pub fn start_file(&mut self, name: &str, modified: u64, size: u64) -> Result<(), ZipError> {
        if self.current.is_some() {
            return error("a file is still being written");
        }
        let (name, flags) = name_and_flags(name);
        let record = Record {
            name,
            flags,
            method: DEFLATED,
            dos_time: dos_time(modified),
            modified,
            crc: 0,
            compressed: 0,
            size: 0,
            offset: self.position,
            attributes: ATTRIBUTE_ARCHIVE,
            local_zip64: self.force_zip64 || size >= ZIP64_LIMIT - (ZIP64_LIMIT >> 8),
        };
        self.local_header(&record)?;
        let data_start = self.position;
        self.current = Some(Current { record, deflater: Some(Box::new(Deflater::new(self.level))), crc: Crc32::new(), data_start, restored: false });
        Ok(())
    }

    /// More of the current file's data.
    pub fn write_data(&mut self, data: &[u8]) -> Result<(), ZipError> {
        let Some(current) = &mut self.current else {
            return error("no file is being written");
        };
        current.crc.update(data);
        current.record.size += data.len() as u64;
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.clear();
        match &mut current.deflater {
            Some(deflater) => deflater.write(data, &mut scratch),
            None => scratch.extend_from_slice(data),
        }
        let result = self.put(&scratch);
        self.scratch = scratch;
        Ok(result?)
    }

    /// End the current file. False: its data did not get smaller, and is
    /// to be written again, stored (hand it over again with `write_data`,
    /// then call this once more).
    pub fn finish_file(&mut self) -> Result<bool, ZipError> {
        let Some(mut current) = self.current.take() else {
            return error("no file is being written");
        };
        if let Some(mut deflater) = current.deflater.take() {
            let mut tail = Vec::new();
            deflater.finish(&mut tail);
            self.put(&tail)?;
        }
        let compressed = self.position - current.data_start;
        if current.record.method == DEFLATED && compressed >= current.record.size && current.record.size > 0 && !current.restored {
            // Again, stored.
            self.out.seek(SeekFrom::Start(current.data_start))?;
            self.position = current.data_start;
            current.record.method = STORED;
            current.record.size = 0;
            current.crc = Crc32::new();
            current.restored = true;
            self.current = Some(current);
            return Ok(false);
        }
        let mut record = current.record;
        record.compressed = compressed;
        record.crc = current.crc.value();
        if !record.local_zip64 && (record.size >= ZIP64_LIMIT || record.compressed >= ZIP64_LIMIT) {
            return error("the file grew while it was being compressed");
        }
        // Fill in the local header.
        let end = self.position;
        self.out.seek(SeekFrom::Start(record.offset + 8))?;
        self.out.write_all(&record.method.to_le_bytes())?;
        self.out.seek(SeekFrom::Start(record.offset + 14))?;
        self.out.write_all(&record.crc.to_le_bytes())?;
        if record.local_zip64 {
            self.out.seek(SeekFrom::Start(record.offset + 30 + record.name.len() as u64 + 4))?;
            self.out.write_all(&record.size.to_le_bytes())?;
            self.out.write_all(&record.compressed.to_le_bytes())?;
        } else {
            self.out.write_all(&(record.compressed as u32).to_le_bytes())?;
            self.out.write_all(&(record.size as u32).to_le_bytes())?;
        }
        self.out.seek(SeekFrom::Start(end))?;
        self.records.push(record);
        Ok(true)
    }

    /// Write the central directory and the end records; the ZIP file is
    /// complete.
    pub fn finish(mut self) -> Result<W, ZipError> {
        if self.current.is_some() {
            return error("a file is still being written");
        }
        let directory_offset = self.position;
        let records = std::mem::take(&mut self.records);
        let mut directory = Vec::new();
        for record in &records {
            let mut extra = Vec::new();
            let mut zip64 = Vec::new();
            let big = |value: u64| self.force_zip64 || value >= ZIP64_LIMIT;
            if big(record.size) {
                zip64.extend_from_slice(&record.size.to_le_bytes());
            }
            if big(record.compressed) {
                zip64.extend_from_slice(&record.compressed.to_le_bytes());
            }
            if big(record.offset) {
                zip64.extend_from_slice(&record.offset.to_le_bytes());
            }
            if !zip64.is_empty() {
                extra.extend_from_slice(&EXTRA_ZIP64.to_le_bytes());
                extra.extend_from_slice(&(zip64.len() as u16).to_le_bytes());
                extra.extend_from_slice(&zip64);
            }
            extra.extend_from_slice(&EXTRA_TIMESTAMP.to_le_bytes());
            extra.extend_from_slice(&5u16.to_le_bytes());
            extra.push(1);
            extra.extend_from_slice(&(record.modified.min(u32::MAX as u64) as u32).to_le_bytes());
            let clip = |value: u64| if big(value) { ZIP64_LIMIT as u32 } else { value as u32 };
            directory.extend_from_slice(&CENTRAL_HEADER.to_le_bytes());
            directory.extend_from_slice(&MADE_BY.to_le_bytes());
            directory.extend_from_slice(&(if zip64.is_empty() && !record.local_zip64 { 20u16 } else { 45 }).to_le_bytes());
            directory.extend_from_slice(&record.flags.to_le_bytes());
            directory.extend_from_slice(&record.method.to_le_bytes());
            directory.extend_from_slice(&(record.dos_time as u16).to_le_bytes());
            directory.extend_from_slice(&((record.dos_time >> 16) as u16).to_le_bytes());
            directory.extend_from_slice(&record.crc.to_le_bytes());
            directory.extend_from_slice(&clip(record.compressed).to_le_bytes());
            directory.extend_from_slice(&clip(record.size).to_le_bytes());
            directory.extend_from_slice(&(record.name.len() as u16).to_le_bytes());
            directory.extend_from_slice(&(extra.len() as u16).to_le_bytes());
            directory.extend_from_slice(&0u16.to_le_bytes());
            directory.extend_from_slice(&0u16.to_le_bytes());
            directory.extend_from_slice(&0u16.to_le_bytes());
            directory.extend_from_slice(&record.attributes.to_le_bytes());
            directory.extend_from_slice(&clip(record.offset).to_le_bytes());
            directory.extend_from_slice(&record.name);
            directory.extend_from_slice(&extra);
            if directory.len() >= 1 << 20 {
                self.put(&directory)?;
                directory.clear();
            }
        }
        self.put(&directory)?;
        let directory_size = self.position - directory_offset;
        let count = records.len() as u64;
        let needs_zip64 = self.force_zip64 || count >= 0xFFFF || directory_size >= ZIP64_LIMIT || directory_offset >= ZIP64_LIMIT;
        let mut end = Vec::new();
        if needs_zip64 {
            let zip64_offset = self.position;
            end.extend_from_slice(&ZIP64_END.to_le_bytes());
            end.extend_from_slice(&44u64.to_le_bytes());
            end.extend_from_slice(&MADE_BY.to_le_bytes());
            end.extend_from_slice(&45u16.to_le_bytes());
            end.extend_from_slice(&0u32.to_le_bytes());
            end.extend_from_slice(&0u32.to_le_bytes());
            end.extend_from_slice(&count.to_le_bytes());
            end.extend_from_slice(&count.to_le_bytes());
            end.extend_from_slice(&directory_size.to_le_bytes());
            end.extend_from_slice(&directory_offset.to_le_bytes());
            end.extend_from_slice(&ZIP64_LOCATOR.to_le_bytes());
            end.extend_from_slice(&0u32.to_le_bytes());
            end.extend_from_slice(&zip64_offset.to_le_bytes());
            end.extend_from_slice(&1u32.to_le_bytes());
        }
        let small = |value: u64, limit: u64| if needs_zip64 && (self.force_zip64 || value >= limit) { limit } else { value.min(limit) };
        end.extend_from_slice(&END_OF_DIRECTORY.to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());
        end.extend_from_slice(&(small(count, 0xFFFF) as u16).to_le_bytes());
        end.extend_from_slice(&(small(count, 0xFFFF) as u16).to_le_bytes());
        end.extend_from_slice(&(small(directory_size, ZIP64_LIMIT) as u32).to_le_bytes());
        end.extend_from_slice(&(small(directory_offset, ZIP64_LIMIT) as u32).to_le_bytes());
        end.extend_from_slice(&0u16.to_le_bytes());
        self.put(&end)?;
        let length = self.position;
        self.out.flush()?;
        self.out.truncate(length)?;
        Ok(self.out)
    }

    /// The output, unfinished (for removing it after a Cancel).
    pub fn into_inner(self) -> W {
        self.out
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::archive::zip::read::{Archive, EntryReader};
    use std::io::Cursor;

    fn noise(n: usize) -> Vec<u8> {
        let mut x = 0x2545_F491_4F6C_DD1Du64;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }

    /// Write files (name, data) and folders (name ending in /).
    fn make(items: &[(&str, Vec<u8>)], zip64: bool) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()), 6);
        writer.force_zip64 = zip64;
        for (name, data) in items {
            if name.ends_with('/') {
                writer.add_directory(name, 1_700_000_000).unwrap();
                continue;
            }
            writer.start_file(name, 1_700_000_000, data.len() as u64).unwrap();
            // In pieces, as the shell hands them over.
            loop {
                for piece in data.chunks(10_000) {
                    writer.write_data(piece).unwrap();
                }
                if writer.finish_file().unwrap() {
                    break;
                }
            }
        }
        writer.finish().unwrap().into_inner()
    }

    fn contents(zip: &[u8]) -> Vec<(String, Vec<u8>, u16)> {
        let mut cursor = Cursor::new(zip);
        let archive = Archive::read(&mut cursor).unwrap();
        archive
            .entries
            .iter()
            .map(|entry| {
                let data = if entry.is_dir { Vec::new() } else { EntryReader::open(&mut cursor, entry).unwrap().read_all(&mut cursor).unwrap() };
                (entry.name.clone(), data, entry.method)
            })
            .collect()
    }

    #[test]
    fn files_and_folders_round_trip() {
        let text = b"Open The Window ".repeat(1000);
        let items = [("docs/", Vec::new()), ("docs/readme.txt", text.clone()), ("empty.bin", Vec::new()), ("one", vec![42]), ("Zażółć gęślą.txt", b"unicode".to_vec())];
        let zip = make(&items, false);
        let read = contents(&zip);
        assert_eq!(read.len(), 5);
        for ((name, data), (read_name, read_data, _)) in items.iter().zip(&read) {
            assert_eq!(name, read_name);
            assert_eq!(data, read_data);
        }
        // Text is deflated; a byte is stored (deflate makes it no smaller).
        assert_eq!(read[1].2, DEFLATED);
        assert_eq!(read[3].2, STORED);
        assert!(zip.len() < text.len() / 10);
        let archive = Archive::read(&mut Cursor::new(&zip)).unwrap();
        let unicode = &archive.entries[4];
        assert_ne!(unicode.flags & FLAG_UTF8, 0, "non-ASCII names have the UTF-8 flag");
        assert_eq!(archive.entries[1].flags & FLAG_UTF8, 0);
        assert!(archive.entries[0].is_dir);
        assert_eq!(archive.entries[1].modified(), 1_700_000_000);
        assert_eq!(unix_time(archive.entries[1].dos_time), 1_700_000_000);
    }

    #[test]
    fn incompressible_files_are_stored() {
        let data = noise(300_000);
        let zip = make(&[("random.bin", data.clone()), ("after.txt", b"after after after after".to_vec())], false);
        let read = contents(&zip);
        assert_eq!(read[0].2, STORED);
        assert_eq!(read[0].1, data);
        assert_eq!(read[1].1, b"after after after after");
        assert!(zip.len() < data.len() + 400);
    }

    #[test]
    fn the_last_file_stored_again_leaves_no_tail() {
        let data = noise(50_000);
        let zip = make(&[("random.bin", data.clone())], false);
        // Exactly: headers, the data, the directory and the end record.
        let name = "random.bin".len();
        assert_eq!(zip.len(), 30 + name + 9 + data.len() + 46 + name + 9 + 22);
        assert_eq!(contents(&zip)[0].1, data);
    }

    #[test]
    fn zip64_records_are_written_and_read() {
        let items = [("a/", Vec::new()), ("a/b.txt", b"zip64 zip64 zip64".repeat(100)), ("c.bin", noise(1000))];
        let zip = make(&items, true);
        let archive = Archive::read(&mut Cursor::new(&zip)).unwrap();
        assert_eq!(archive.entries.len(), 3);
        // The locator and Zip64 end record are there.
        let locator = zip.len() - 22 - 20;
        assert_eq!(u32::from_le_bytes(zip[locator..locator + 4].try_into().unwrap()), ZIP64_LOCATOR);
        let read = contents(&zip);
        for ((_, data), (_, read_data, _)) in items.iter().zip(&read) {
            assert_eq!(data, read_data);
        }
    }

    #[test]
    fn a_zip64_directory_whose_offset_and_size_wrap_is_refused() {
        // #352: offset near 2^64 and 512 MiB of directory add up to a few
        // bytes, which passed the check and then made 512 MiB to read into.
        let mut zip = make(&[("a.txt", b"zip64".to_vec())], true);
        assert!(Archive::read(&mut Cursor::new(&zip)).is_ok());
        let at = zip.windows(4).rposition(|w| w == ZIP64_END.to_le_bytes()).unwrap();
        zip[at + 40..at + 48].copy_from_slice(&(512u64 << 20).to_le_bytes());
        zip[at + 48..at + 56].copy_from_slice(&0u64.wrapping_sub(512 << 20).wrapping_add(16).to_le_bytes());
        assert!(Archive::read(&mut Cursor::new(&zip)).is_err());
    }

    #[test]
    fn many_entries_take_zip64_counts() {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()), 1);
        for i in 0..70_000u32 {
            writer.add_directory(&format!("{i}"), 0).unwrap();
        }
        let zip = writer.finish().unwrap().into_inner();
        let archive = Archive::read(&mut Cursor::new(&zip)).unwrap();
        assert_eq!(archive.entries.len(), 70_000);
        assert_eq!(archive.entries[69_999].name, "69999/");
    }
}
