//! Reading ZIP files: the central directory (Zip64 included), and each
//! entry's data, stored or deflated, checked against its CRC-32.
//!
//! The central directory is what counts (as for every unzip tool): it has
//! the sizes even for entries written with data descriptors, and the names
//! and times. An entry's local header is only read for where its data
//! starts.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::io::{Read, Seek, SeekFrom};

use super::*;
use crate::archive::crc32::Crc32;
use crate::archive::inflate::Inflater;

/// An entry of the central directory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    /// As stored: `/` between folders, a folder's name ends with `/`.
    pub name: String,
    pub is_dir: bool,
    pub method: u16,
    pub flags: u16,
    pub crc: u32,
    pub compressed: u64,
    pub size: u64,
    pub header_offset: u64,
    /// MS-DOS date << 16 | time.
    pub dos_time: u32,
    /// The extended timestamp's or NTFS times' modification time (Unix).
    pub modified_unix: Option<u64>,
    pub external_attributes: u32,
}

impl Entry {
    /// The last change, as a Unix time.
    pub fn modified(&self) -> u64 {
        self.modified_unix.unwrap_or_else(|| unix_time(self.dos_time))
    }

    /// A symbolic link, as Unix tools store one: its mode (the external
    /// attributes' high half) has the file type S_IFLNK. Its data is the
    /// path it points at; it is not extracted (as a file it would be that
    /// path's text, as a link it could lead out of the folder): a
    /// `Listing` leaves it out.
    pub fn symlink(&self) -> bool {
        (self.external_attributes >> 16) & 0xF000 == 0xA000
    }

    pub fn encrypted(&self) -> bool {
        self.flags & (FLAG_ENCRYPTED | FLAG_STRONG_ENCRYPTION) != 0 || self.method == 99
    }

    /// Why the entry cannot be extracted, if it cannot.
    pub fn unsupported(&self) -> Option<String> {
        if self.encrypted() {
            return Some(format!("{} is encrypted (password-protected); encrypted ZIP files are not supported.", self.name));
        }
        if self.method != STORED && self.method != DEFLATED {
            return Some(format!("{} is compressed with {}, which is not supported (only Stored and Deflate are).", self.name, method_name(self.method)));
        }
        None
    }
}

/// A ZIP file's directory.
#[derive(Clone, Debug, Default)]
pub struct Archive {
    pub entries: Vec<Entry>,
    pub comment: String,
}

fn u16_at(data: &[u8], at: usize) -> u16 {
    data.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    data.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn u64_at(data: &[u8], at: usize) -> u64 {
    data.get(at..at + 8).map_or(0, |b| u64::from_le_bytes(b.try_into().expect("8 bytes")))
}

fn read_at<R: Read + Seek + ?Sized>(reader: &mut R, offset: u64, length: usize) -> Result<Vec<u8>, ZipError> {
    reader.seek(SeekFrom::Start(offset))?;
    let mut data = vec![0u8; length];
    reader.read_exact(&mut data).map_err(|_| ZipError("the ZIP file is truncated".into()))?;
    Ok(data)
}

/// Extra fields: (id, data).
fn extra_fields(mut extra: &[u8]) -> Vec<(u16, &[u8])> {
    let mut fields = Vec::new();
    while extra.len() >= 4 {
        let id = u16_at(extra, 0);
        let size = u16_at(extra, 2) as usize;
        let Some(data) = extra.get(4..4 + size) else {
            break;
        };
        fields.push((id, data));
        extra = &extra[4 + size..];
    }
    fields
}

impl Archive {
    /// Read the central directory of a ZIP file.
    pub fn read<R: Read + Seek + ?Sized>(reader: &mut R) -> Result<Self, ZipError> {
        let length = reader.seek(SeekFrom::End(0))?;
        if length < 22 {
            return error("This is not a ZIP file (it is too short).");
        }
        // The end record is in the last 64 KiB + 22 bytes (after it, only
        // the comment).
        let tail_length = length.min(65_535 + 22) as usize;
        let tail_start = length - tail_length as u64;
        let tail = read_at(reader, tail_start, tail_length)?;
        let end = (0..=tail_length - 22)
            .rev()
            .find(|&at| u32_at(&tail, at) == END_OF_DIRECTORY && at + 22 + u16_at(&tail, at + 20) as usize <= tail_length)
            .ok_or_else(|| ZipError("This is not a ZIP file, or it is damaged (no central directory).".into()))?;
        let record = &tail[end..];
        let mut count = u16_at(record, 10) as u64;
        let mut directory_size = u32_at(record, 12) as u64;
        let mut directory_offset = u32_at(record, 16) as u64;
        let comment_length = u16_at(record, 20) as usize;
        let comment = from_cp437(&record[22..22 + comment_length]);
        let end_offset = tail_start + end as u64;
        // Zip64: a locator just before the end record points at the
        // Zip64 end record with the full numbers.
        if end >= 20 && u32_at(&tail, end - 20) == ZIP64_LOCATOR {
            let zip64_offset = u64_at(&tail, end - 20 + 8);
            let zip64 = read_at(reader, zip64_offset, 56)?;
            if u32_at(&zip64, 0) != ZIP64_END {
                return error("The ZIP file is damaged (bad Zip64 end record).");
            }
            count = u64_at(&zip64, 32);
            directory_size = u64_at(&zip64, 40);
            directory_offset = u64_at(&zip64, 48);
        }
        // (Zip64's numbers are 64-bit: their sum wrapped, and passed, #352.)
        if directory_offset.checked_add(directory_size).is_none_or(|end| end > end_offset) {
            return error("The ZIP file is damaged (the central directory is out of place).");
        }
        // Data before the archive (a self-extractor's program, say) moves
        // every offset by the same amount.
        let shift = end_offset.saturating_sub(directory_offset + directory_size);
        let shift = if end >= 20 && u32_at(&tail, end - 20) == ZIP64_LOCATOR { 0 } else { shift };
        if directory_size > 512 * 1024 * 1024 {
            return error("The ZIP file's directory is too large.");
        }
        let directory = read_at(reader, directory_offset + shift, directory_size as usize)?;
        let mut entries = Vec::with_capacity(count.min(1 << 20) as usize);
        let mut at = 0usize;
        while at + 46 <= directory.len() && u32_at(&directory, at) == CENTRAL_HEADER {
            let flags = u16_at(&directory, at + 8);
            let method = u16_at(&directory, at + 10);
            let dos_time = (u16_at(&directory, at + 14) as u32) << 16 | u16_at(&directory, at + 12) as u32;
            let crc = u32_at(&directory, at + 16);
            let mut compressed = u32_at(&directory, at + 20) as u64;
            let mut size = u32_at(&directory, at + 24) as u64;
            let name_length = u16_at(&directory, at + 28) as usize;
            let extra_length = u16_at(&directory, at + 30) as usize;
            let comment_length = u16_at(&directory, at + 32) as usize;
            let external_attributes = u32_at(&directory, at + 38);
            let mut header_offset = u32_at(&directory, at + 42) as u64;
            let name_start = at + 46;
            let extra_start = name_start + name_length;
            let next = extra_start + extra_length + comment_length;
            if next > directory.len() {
                return error("The ZIP file's central directory is truncated.");
            }
            let raw_name = &directory[name_start..extra_start];
            let mut name = decode_name_from(raw_name, flags, directory[at + 5]);
            let mut modified_unix = None;
            for (id, data) in extra_fields(&directory[extra_start..extra_start + extra_length]) {
                match id {
                    EXTRA_ZIP64 => {
                        // Only the fields whose header value is all ones,
                        // in this order.
                        let mut field = 0;
                        if size == 0xFFFF_FFFF {
                            size = u64_at(data, field);
                            field += 8;
                        }
                        if compressed == 0xFFFF_FFFF {
                            compressed = u64_at(data, field);
                            field += 8;
                        }
                        if header_offset == 0xFFFF_FFFF {
                            header_offset = u64_at(data, field);
                        }
                    }
                    EXTRA_TIMESTAMP if data.len() >= 5 && data[0] & 1 != 0 => {
                        modified_unix = Some(u32_at(data, 1) as u64);
                    }
                    EXTRA_NTFS if modified_unix.is_none() => {
                        // Reserved, then tags; tag 1 has the three times.
                        let mut tags = &data[data.len().min(4)..];
                        while tags.len() >= 4 {
                            let (tag, tag_size) = (u16_at(tags, 0), u16_at(tags, 2) as usize);
                            if tag == 1 && tag_size >= 8 && tags.len() >= 12 {
                                modified_unix = Some(filetime_to_unix(u64_at(tags, 4)));
                            }
                            tags = &tags[(4 + tag_size).min(tags.len())..];
                        }
                    }
                    EXTRA_UNICODE_PATH if data.len() > 5 && data[0] == 1 => {
                        // Info-ZIP's UTF-8 name, if made for this name.
                        if u32_at(data, 1) == crate::archive::crc32::crc32(raw_name) {
                            name = String::from_utf8_lossy(&data[5..]).into_owned();
                        }
                    }
                    _ => {}
                }
            }
            let is_dir = name.ends_with('/') || name.ends_with('\\') || (external_attributes & 0x10 != 0 && size == 0 && (directory[at + 5] == 0 || directory[at + 5] == 10 || directory[at + 5] == 11));
            entries.push(Entry {
                name,
                is_dir,
                method,
                flags,
                crc,
                compressed,
                size,
                header_offset: header_offset + shift,
                dos_time,
                modified_unix,
                external_attributes,
            });
            at = next;
        }
        if (entries.len() as u64) < count.min(0xFFFF) && count != 0xFFFF {
            return error("The ZIP file's central directory is damaged (entries are missing).");
        }
        Ok(Self { entries, comment })
    }
}

/// Reads one entry's data, a piece at a time, and checks it.
pub struct EntryReader {
    /// Where the next compressed byte is in the ZIP file.
    position: u64,
    left: u64,
    inflater: Option<Inflater>,
    crc: Crc32,
    out: u64,
    size: u64,
    expected_crc: u32,
    name: String,
    done: bool,
}

/// The ZIP file from a position on, no further than `left` bytes.
struct Slice<'a, R: ?Sized> {
    reader: &'a mut R,
    position: &'a mut u64,
    left: &'a mut u64,
}

impl<R: Read + Seek + ?Sized> Read for Slice<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let n = (buffer.len() as u64).min(*self.left) as usize;
        if n == 0 {
            return Ok(0);
        }
        self.reader.seek(SeekFrom::Start(*self.position))?;
        let n = self.reader.read(&mut buffer[..n])?;
        *self.position += n as u64;
        *self.left -= n as u64;
        Ok(n)
    }
}

impl EntryReader {
    /// Get ready to read `entry` (an error if it is encrypted or its
    /// method is not supported).
    pub fn open<R: Read + Seek + ?Sized>(reader: &mut R, entry: &Entry) -> Result<Self, ZipError> {
        if let Some(why) = entry.unsupported() {
            return Err(ZipError(why));
        }
        let header = read_at(reader, entry.header_offset, 30)?;
        if u32_at(&header, 0) != LOCAL_HEADER {
            return error(format!("The ZIP file is damaged ({} has no local header).", entry.name));
        }
        let data = entry.header_offset + 30 + u16_at(&header, 26) as u64 + u16_at(&header, 28) as u64;
        Ok(Self {
            position: data,
            left: entry.compressed,
            inflater: (entry.method == DEFLATED).then(Inflater::new),
            crc: Crc32::new(),
            out: 0,
            size: entry.size,
            expected_crc: entry.crc,
            name: entry.name.clone(),
            done: false,
        })
    }

    /// Decompressed bytes so far.
    pub fn produced(&self) -> u64 {
        self.out
    }

    /// Add about `limit` more bytes of the entry to `out`; true at its end
    /// (its size and CRC-32 then checked).
    pub fn read<R: Read + Seek + ?Sized>(&mut self, reader: &mut R, out: &mut Vec<u8>, limit: usize) -> Result<bool, ZipError> {
        if self.done {
            return Ok(true);
        }
        let start = out.len();
        let mut slice = Slice { reader, position: &mut self.position, left: &mut self.left };
        let ended = match &mut self.inflater {
            Some(inflater) => inflater
                .inflate(&mut slice, out, limit)
                .map_err(|e| ZipError(format!("{} is damaged: {e}.", self.name)))?,
            None => {
                let n = (*slice.left).min(limit as u64) as usize;
                out.resize(start + n, 0);
                slice.read_exact(&mut out[start..]).map_err(|_| ZipError(format!("{} is truncated.", self.name)))?;
                *slice.left == 0
            }
        };
        self.crc.update(&out[start..]);
        self.out += (out.len() - start) as u64;
        if self.out > self.size {
            return error(format!("{} is damaged: it is longer than its directory entry says.", self.name));
        }
        if ended {
            self.done = true;
            if self.out != self.size {
                return error(format!("{} is damaged: it is shorter than its directory entry says.", self.name));
            }
            if self.crc.value() != self.expected_crc {
                return error(format!("{} is damaged: its CRC-32 check failed.", self.name));
            }
        }
        Ok(ended)
    }

    /// All of the entry's data.
    pub fn read_all<R: Read + Seek + ?Sized>(&mut self, reader: &mut R) -> Result<Vec<u8>, ZipError> {
        let mut out = Vec::with_capacity(self.size.min(1 << 30) as usize);
        while !self.read(reader, &mut out, 1 << 20)? {}
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use std::io::Cursor;

    fn extract(zip: &[u8]) -> Vec<(String, Result<Vec<u8>, ZipError>)> {
        let mut cursor = Cursor::new(zip);
        let archive = Archive::read(&mut cursor).unwrap();
        archive
            .entries
            .iter()
            .map(|entry| (entry.name.clone(), EntryReader::open(&mut cursor, entry).and_then(|mut r| r.read_all(&mut cursor))))
            .collect()
    }

    #[test]
    fn data_descriptors_are_read_by_the_central_directory() {
        // Python's zipfile writing to a pipe: sizes and CRC after the data.
        let zip = include_bytes!("testdata/fx-desc.zip");
        let archive = Archive::read(&mut Cursor::new(&zip[..])).unwrap();
        assert_ne!(archive.entries[0].flags & 8, 0, "it has a data descriptor");
        let files = extract(zip);
        assert_eq!(files[0].0, "streamed.txt");
        assert_eq!(files[0].1.as_ref().unwrap(), &b"descriptor ".repeat(20));
    }

    #[test]
    fn zip64_and_utf8_names_from_python() {
        let files = extract(include_bytes!("testdata/fx-py64.zip"));
        assert_eq!(files[0].0, "dir/a.txt");
        assert_eq!(files[0].1.as_ref().unwrap(), &b"zip64 ".repeat(50));
        assert_eq!(files[1].0, "café.txt");
        assert_eq!(files[1].1.as_ref().unwrap(), b"utf8");
    }

    #[test]
    fn encrypted_and_unknown_methods_say_so() {
        let files = extract(include_bytes!("testdata/fx-enc.zip"));
        let why = files[0].1.as_ref().unwrap_err().0.clone();
        assert!(why.contains("encrypted") && why.contains("not supported"), "{why}");
        let files = extract(include_bytes!("testdata/fx-bz2.zip"));
        let why = files[0].1.as_ref().unwrap_err().0.clone();
        assert!(why.contains("BZip2") && why.contains("not supported"), "{why}");
    }

    #[test]
    fn a_bad_crc_or_truncated_data_is_an_error() {
        let mut zip = include_bytes!("testdata/fx-py64.zip").to_vec();
        // The second entry's CRC-32 in the central directory, changed.
        let second = zip.windows(4).enumerate().filter(|(_, w)| *w == CENTRAL_HEADER.to_le_bytes()).nth(1).unwrap().0;
        zip[second + 16] ^= 1;
        let files = extract(&zip);
        assert!(files[0].1.is_ok());
        assert!(files[1].1.as_ref().unwrap_err().0.contains("CRC"), "{:?}", files[1].1);
        // Not a ZIP file at all, or cut short.
        assert!(Archive::read(&mut Cursor::new(&b"not a zip file, just some text here"[..])).is_err());
        let zip = include_bytes!("testdata/fx-desc.zip");
        assert!(Archive::read(&mut Cursor::new(&zip[..zip.len() - 30])).is_err());
    }

    #[test]
    fn a_self_extractor_stub_before_the_archive_is_allowed_for() {
        let mut zip = vec![b'M', b'Z'];
        zip.extend(std::iter::repeat_n(0u8, 1000));
        zip.extend_from_slice(include_bytes!("testdata/fx-desc.zip"));
        assert_eq!(extract(&zip)[0].1.as_ref().unwrap(), &b"descriptor ".repeat(20));
    }
}
