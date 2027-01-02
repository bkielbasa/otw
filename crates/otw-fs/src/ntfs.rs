//! NTFS: the file system of Windows NT and its successors, read and (on a
//! clean volume, `write`) written: files made, replaced, removed and
//! renamed, directories made and removed.
//!
//! What is read: the boot sector, the $MFT (fragmented too, through its
//! own $DATA runs and attribute list), multi-sector fixups, attribute
//! lists, resident and non-resident attributes, sparse and LZNT1
//! compressed data, directory indexes ($INDEX_ROOT and $INDEX_ALLOCATION
//! B-trees in $UpCase order), Win32, DOS and POSIX names, times, file
//! attributes, hard links, named data streams (`file:stream`), reparse
//! points: symbolic links and junctions followed for reading within the
//! volume (`link`), files compressed by Windows' overlay filter read
//! (`wof`), others reported.
//!
//! The volume's bytes are not trusted: every structure is checked before
//! it is used, and loops are bounded (no cycles in index trees, a limit on
//! attribute list records), so a corrupt volume gives errors, not panics.
//!
//! A volume is written only when that is safe: version 3.x, not marked
//! dirty, its $LogFile clean (no Windows hibernation or Fast Startup
//! pending), a geometry the writer knows. Otherwise it is mounted
//! read-only (`read_only_reason` says why).
//!
//! It needs only `core` and `alloc` (the bare-metal kernel builds it), and
//! reads through the same `Volume` as FAT32.

mod index;
mod link;
pub mod lznt1;
mod record;
mod wof;
mod write;

#[cfg(any(test, feature = "testing"))]
pub mod testing;
#[cfg(test)]
pub(crate) mod tests;

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::{String, ToString},
    sync::Arc,
    vec,
    vec::Vec,
};

pub use crate::fat32::{MemoryVolume, Volume};
use crate::fat32::Fat32Error;

use index::{Blocks, IndexEntry, IndexRoot, Node, UpCase};
use record::*;
pub use record::Run;

/// The record number in a file reference (the rest is its sequence).
pub(crate) const REF_MASK: u64 = 0x0000_ffff_ffff_ffff;

/// Well-known records.
pub(crate) const MFT_RECORD: u64 = 0;
pub(crate) const MFTMIRR_RECORD: u64 = 1;
pub(crate) const LOGFILE_RECORD: u64 = 2;
pub(crate) const VOLUME_RECORD: u64 = 3;
pub(crate) const ROOT_RECORD: u64 = 5;
pub(crate) const BITMAP_RECORD: u64 = 6;
pub(crate) const UPCASE_RECORD: u64 = 10;
/// Records below this are the volume's own (metafiles, reserved).
pub(crate) const FIRST_USER_RECORD: u64 = 24;

/// The largest file read whole.
const MAX_READ: u64 = 1 << 31;
/// Extension records an attribute list may name.
const MAX_EXTENSION_RECORDS: usize = 1024;

/// Volume flags in $VOLUME_INFORMATION.
pub const VOLUME_DIRTY: u16 = 0x0001;
const VOLUME_UNSAFE: u16 = 0x0001 | 0x0002 | 0x0004 | 0x0010 | 0x0020 | 0x4000;

/// File attributes (as Windows has them).
pub const FILE_ATTRIBUTE_READONLY: u32 = 0x0001;
pub const FILE_ATTRIBUTE_HIDDEN: u32 = 0x0002;
pub const FILE_ATTRIBUTE_SYSTEM: u32 = 0x0004;
pub const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0010;
pub const FILE_ATTRIBUTE_ARCHIVE: u32 = 0x0020;
pub const FILE_ATTRIBUTE_SPARSE_FILE: u32 = 0x0200;
pub const FILE_ATTRIBUTE_TEMPORARY: u32 = 0x0100;
pub const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
pub const FILE_ATTRIBUTE_NOT_CONTENT_INDEXED: u32 = 0x2000;
pub const FILE_ATTRIBUTE_NO_SCRUB_DATA: u32 = 0x2_0000;
/// What SetFileAttributes sets of a file's attributes: read-only, hidden,
/// system, archive, temporary, offline, not content indexed, no scrub
/// data (`attr1242.c` on Windows, #1242).
pub const SETTABLE_ATTRIBUTES: u32 = FILE_ATTRIBUTE_READONLY
    | FILE_ATTRIBUTE_HIDDEN
    | FILE_ATTRIBUTE_SYSTEM
    | FILE_ATTRIBUTE_ARCHIVE
    | FILE_ATTRIBUTE_TEMPORARY
    | FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED
    | FILE_ATTRIBUTE_NO_SCRUB_DATA;
pub const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
pub const FILE_ATTRIBUTE_COMPRESSED: u32 = 0x0800;
pub const FILE_ATTRIBUTE_ENCRYPTED: u32 = 0x4000;

/// Reparse tags.
pub const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xa000_0003;
pub const IO_REPARSE_TAG_SYMLINK: u32 = 0xa000_000c;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NtfsError {
    /// Not an NTFS volume at all.
    NotNtfs(String),
    /// A structure on the volume is not what NTFS writes.
    Corrupt(String),
    /// Valid NTFS, but something OTW does not handle.
    Unsupported(String),
    NotFound(String),
    NotADirectory(String),
    IsADirectory(String),
    AlreadyExists(String),
    DirectoryNotEmpty(String),
    InvalidName(String),
    /// A reparse point (junction, symbolic link, ...), not followed.
    ReparsePoint(String, u32),
    /// The volume is mounted read-only (why).
    ReadOnly(String),
    /// No free clusters or records left.
    Full,
    TooLarge(u64),
    /// The volume under the file system failed.
    Volume(Fat32Error),
}

impl From<Fat32Error> for NtfsError {
    fn from(error: Fat32Error) -> Self {
        Self::Volume(error)
    }
}

impl core::fmt::Display for NtfsError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::NotNtfs(why) => write!(f, "not an NTFS volume: {why}"),
            Self::Corrupt(why) => write!(f, "corrupt NTFS volume: {why}"),
            Self::Unsupported(why) => write!(f, "unsupported NTFS feature: {why}"),
            Self::NotFound(path) => write!(f, "NTFS path not found: {path}"),
            Self::NotADirectory(path) => write!(f, "NTFS path is not a directory: {path}"),
            Self::IsADirectory(path) => write!(f, "NTFS path is a directory: {path}"),
            Self::AlreadyExists(path) => write!(f, "NTFS path exists: {path}"),
            Self::DirectoryNotEmpty(path) => write!(f, "NTFS directory is not empty: {path}"),
            Self::InvalidName(name) => write!(f, "not a valid NTFS name: {name:?}"),
            Self::ReparsePoint(path, tag) => write!(f, "{path} is a reparse point (tag {tag:#x}), not followed"),
            Self::ReadOnly(why) => write!(f, "the NTFS volume is read-only: {why}"),
            Self::Full => write!(f, "the NTFS volume is full"),
            Self::TooLarge(size) => write!(f, "{size} bytes is too large to read at once"),
            Self::Volume(error) => write!(f, "{error}"),
        }
    }
}

impl core::error::Error for NtfsError {}

/// A directory entry (or a path's entry).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NtfsEntry {
    /// The Win32 (or POSIX) name.
    pub name: String,
    /// The DOS 8.3 name beside it (empty if none).
    pub short_name: String,
    /// The file's MFT record.
    pub record: u64,
    pub directory: bool,
    /// Bytes in its data.
    pub size: u64,
    /// Bytes allocated for its data.
    pub allocated: u64,
    /// FILE_ATTRIBUTE_* flags.
    pub attributes: u32,
    /// Unix seconds.
    pub created: u64,
    pub modified: u64,
    pub accessed: u64,
    /// When the record last changed.
    pub changed: u64,
    /// The four times as NTFS keeps them (100 ns since 1601): created,
    /// written, changed, accessed.
    pub nt_times: [u64; 4],
    /// The reparse tag (0: not a reparse point).
    pub reparse_tag: u32,
    /// Hard links (names) the file has.
    pub links: u16,
}

impl NtfsEntry {
    pub fn is_directory(&self) -> bool {
        self.directory
    }
}

/// 100 ns intervals since 1601 to Unix seconds (0 before 1970).
pub fn unix_time(nt: u64) -> u64 {
    (nt / 10_000_000).saturating_sub(11_644_473_600)
}

/// Unix seconds to NTFS time.
pub fn nt_time(unix: u64) -> u64 {
    unix.saturating_add(11_644_473_600).saturating_mul(10_000_000)
}

/// 100 ns intervals since 1601 to Unix milliseconds (0 before 1970).
pub fn unix_ms(nt: u64) -> u64 {
    (nt / 10_000).saturating_sub(11_644_473_600_000)
}

/// Unix milliseconds to NTFS time.
pub fn nt_time_ms(unix_ms: u64) -> u64 {
    unix_ms.saturating_add(11_644_473_600_000).saturating_mul(10_000)
}

/// The parts of a path, `.` and `..` resolved.
/// A path to a named data stream (`file.txt:stream`, or
/// `file.txt:stream:$DATA`): the file's path and the stream's name.
fn split_stream(path: &str) -> Option<(&str, Vec<u16>)> {
    let name_at = path.rfind(['\\', '/']).map_or(0, |i| i + 1);
    let colon = name_at + path[name_at..].find(':')?;
    let stream = &path[colon + 1..];
    let stream = stream.strip_suffix(":$DATA").or_else(|| stream.strip_suffix(":$data")).unwrap_or(stream);
    if stream.is_empty() || stream.contains(':') {
        return None;
    }
    Some((&path[..colon], stream.encode_utf16().collect()))
}

fn normalize_path(path: &str) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    for part in path.split(['\\', '/']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part.to_string()),
        }
    }
    parts
}

/// A file: its base record's header and every attribute (from extension
/// records too).
#[derive(Clone, Debug)]
pub(crate) struct Inode {
    pub number: u64,
    pub sequence: u16,
    pub flags: u16,
    pub links: u16,
    pub attrs: Vec<Attr>,
    /// Some attributes live in other records (an attribute list).
    pub extended: bool,
}

impl Inode {
    pub fn is_directory(&self) -> bool {
        self.flags & RECORD_IS_DIRECTORY != 0
    }

    pub fn file_ref(&self) -> u64 {
        self.number | (self.sequence as u64) << 48
    }

    /// An attribute's stream, its fragments (non-resident attributes split
    /// over records) joined.
    pub fn stream(&self, kind: u32, name: &[u16]) -> Result<Option<Attr>, NtfsError> {
        let mut parts: Vec<&Attr> = self.attrs.iter().filter(|a| a.kind == kind && a.named(name)).collect();
        let Some(first) = parts.first() else { return Ok(None) };
        if parts.len() == 1 || matches!(first.value, AttrValue::Resident(_)) {
            return Ok(Some((*first).clone()));
        }
        let mut fragments = Vec::new();
        for part in &parts {
            match &part.value {
                AttrValue::NonResident(nr) => fragments.push(nr),
                AttrValue::Resident(_) => return Err(corrupt("an attribute both resident and not")),
            }
        }
        fragments.sort_by_key(|f| f.first_vcn);
        parts.sort_by_key(|a| match &a.value {
            AttrValue::NonResident(nr) => nr.first_vcn,
            AttrValue::Resident(_) => 0,
        });
        if fragments[0].first_vcn != 0 {
            return Err(corrupt("attribute without its first fragment"));
        }
        let mut joined = fragments[0].clone();
        for fragment in &fragments[1..] {
            if fragment.first_vcn != joined.last_vcn.wrapping_add(1) {
                return Err(corrupt("attribute fragments do not join"));
            }
            joined.runs.extend_from_slice(&fragment.runs);
            joined.last_vcn = fragment.last_vcn;
        }
        let mut attr = parts[0].clone();
        attr.value = AttrValue::NonResident(joined);
        Ok(Some(attr))
    }

    pub fn standard(&self) -> Option<&[u8]> {
        self.attrs.iter().find(|a| a.kind == ATTR_STANDARD_INFORMATION).and_then(Attr::resident).filter(|v| v.len() >= 48)
    }

    pub fn file_names(&self) -> Vec<FileName> {
        self.attrs
            .iter()
            .filter(|a| a.kind == ATTR_FILE_NAME)
            .filter_map(|a| a.resident().and_then(|v| FileName::parse(v).ok()))
            .collect()
    }

    pub fn reparse_tag(&self) -> u32 {
        self.attrs
            .iter()
            .find(|a| a.kind == ATTR_REPARSE_POINT)
            .map(|a| a.resident().and_then(|v| v.get(0..4)).map(|t| u32::from_le_bytes(t.try_into().unwrap())).unwrap_or(1))
            .unwrap_or(0)
    }
}

/// A mounted NTFS volume.
#[derive(Clone)]
pub struct NtfsFileSystem {
    volume: Arc<dyn Volume>,
    sector_size: u32,
    cluster_size: u32,
    record_size: u32,
    index_block_size: u32,
    total_clusters: u64,
    mft_lcn: u64,
    mftmirr_lcn: u64,
    /// Records $MFTMirr holds.
    mirror_records: u64,
    /// The $MFT's $DATA runs, and its size in bytes.
    mft_runs: Arc<std::sync::Mutex<(Vec<Run>, u64)>>,
    upcase: Arc<UpCase>,
    label: String,
    version: (u8, u8),
    volume_flags: u16,
    serial: u64,
    /// Why it is not written to (None: it is).
    read_only: Option<String>,
    writer: Arc<std::sync::Mutex<write::WriteState>>,
    clock: fn() -> u64,
}

impl core::fmt::Debug for NtfsFileSystem {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("NtfsFileSystem")
            .field("label", &self.label)
            .field("version", &self.version)
            .field("clusters", &self.total_clusters)
            .field("read_only", &self.read_only)
            .finish()
    }
}

/// Whether a boot sector is NTFS's.
pub fn is_ntfs_boot_sector(sector: &[u8]) -> bool {
    sector.len() >= 512 && &sector[3..11] == b"NTFS    " && sector[510] == 0x55 && sector[511] == 0xaa
}

/// The boot sector's geometry.
struct Geometry {
    sector_size: u32,
    cluster_size: u32,
    record_size: u32,
    index_block_size: u32,
    total_clusters: u64,
    mft_lcn: u64,
    mftmirr_lcn: u64,
    serial: u64,
}

/// A size given as clusters (positive) or as a power of two (negative).
fn clusters_or_shift(value: u8, cluster_size: u32) -> Option<u32> {
    let value = value as i8;
    if value > 0 {
        (value as u32).checked_mul(cluster_size)
    } else if (-31..0).contains(&value) {
        Some(1u32 << (-value) as u32)
    } else {
        None
    }
}

fn parse_boot_sector(boot: &[u8], volume_size: u64) -> Result<Geometry, NtfsError> {
    if !is_ntfs_boot_sector(boot) {
        return Err(NtfsError::NotNtfs("no NTFS boot sector".into()));
    }
    let sector_size = u16_at(boot, 0x0b)? as u32;
    if !(256..=4096).contains(&sector_size) || !sector_size.is_power_of_two() {
        return Err(NtfsError::NotNtfs(format!("bytes per sector {sector_size}")));
    }
    let raw_spc = boot[0x0d];
    let sectors_per_cluster = match raw_spc {
        0 => return Err(NtfsError::NotNtfs("zero sectors per cluster".into())),
        1..=0x80 if raw_spc.is_power_of_two() => raw_spc as u32,
        0xf4..=0xff => 1u32 << (256 - raw_spc as u32),
        _ => return Err(NtfsError::NotNtfs(format!("sectors per cluster {raw_spc:#x}"))),
    };
    let cluster_size = sector_size.checked_mul(sectors_per_cluster).filter(|&c| c <= 2 << 20).ok_or_else(|| NtfsError::Unsupported("cluster size".into()))?;
    let total_sectors = u64_at(boot, 0x28)?;
    let total_clusters = total_sectors / sectors_per_cluster as u64;
    let record_size = clusters_or_shift(boot[0x40], cluster_size).ok_or_else(|| NtfsError::NotNtfs("bad MFT record size".into()))?;
    let index_block_size = clusters_or_shift(boot[0x44], cluster_size).ok_or_else(|| NtfsError::NotNtfs("bad index block size".into()))?;
    if !record_size.is_power_of_two() || !(512..=65536).contains(&record_size) {
        return Err(NtfsError::Unsupported(format!("MFT record size {record_size}")));
    }
    if !index_block_size.is_power_of_two() || !(512..=65536).contains(&index_block_size) {
        return Err(NtfsError::Unsupported(format!("index block size {index_block_size}")));
    }
    let mft_lcn = u64_at(boot, 0x30)?;
    let mftmirr_lcn = u64_at(boot, 0x38)?;
    if total_clusters == 0 || mft_lcn >= total_clusters || mftmirr_lcn >= total_clusters {
        return Err(NtfsError::NotNtfs("the MFT is outside the volume".into()));
    }
    let needed = total_sectors.checked_mul(sector_size as u64).ok_or_else(|| NtfsError::NotNtfs("volume size overflow".into()))?;
    if needed > volume_size {
        return Err(NtfsError::NotNtfs(format!("volume of {needed} bytes on {volume_size} bytes")));
    }
    Ok(Geometry {
        sector_size,
        cluster_size,
        record_size,
        index_block_size,
        total_clusters,
        mft_lcn,
        mftmirr_lcn,
        serial: u64_at(boot, 0x48)?,
    })
}

/// Read `buffer.len()` bytes from `offset` in a stream of `runs`.
fn read_runs(volume: &dyn Volume, cluster_size: u64, runs: &[Run], offset: u64, buffer: &mut [u8]) -> Result<(), NtfsError> {
    let mut done = 0usize;
    while done < buffer.len() {
        let at = offset + done as u64;
        let vcn = at / cluster_size;
        let run = runs.iter().find(|r| r.vcn <= vcn && vcn < r.vcn + r.len).ok_or_else(|| corrupt("stream read beyond its runs"))?;
        let run_end = (run.vcn + run.len) * cluster_size;
        let n = ((run_end - at) as usize).min(buffer.len() - done).min(4 << 20);
        match run.lcn {
            None => buffer[done..done + n].fill(0),
            Some(lcn) => volume.read_at(lcn * cluster_size + (at - run.vcn * cluster_size), &mut buffer[done..done + n])?,
        }
        done += n;
    }
    Ok(())
}

/// Unicode's upper case, the table a volume is read with until (and
/// unless) its own $UpCase is: made once for every volume mounted, not
/// for each (65536 characters looked up, 3 ms a mount in a debug build;
/// a test that mounts 400 corrupted copies spent 1.3 s on it, #937).
fn default_upcase() -> Arc<UpCase> {
    static TABLE: std::sync::OnceLock<Arc<UpCase>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| Arc::new(UpCase::default())).clone()
}

impl NtfsFileSystem {
    /// A volume whose image is in memory.
    pub fn new(image: Vec<u8>) -> Result<Self, NtfsError> {
        Self::from_volume(Arc::new(image))
    }

    pub fn from_volume(volume: Arc<dyn Volume>) -> Result<Self, NtfsError> {
        if volume.size() < 512 {
            return Err(NtfsError::NotNtfs("smaller than a boot sector".into()));
        }
        let mut boot = vec![0u8; 512];
        volume.read_at(0, &mut boot)?;
        let geometry = parse_boot_sector(&boot, volume.size())?;
        let mut fs = Self {
            volume,
            sector_size: geometry.sector_size,
            cluster_size: geometry.cluster_size,
            record_size: geometry.record_size,
            index_block_size: geometry.index_block_size,
            total_clusters: geometry.total_clusters,
            mft_lcn: geometry.mft_lcn,
            mftmirr_lcn: geometry.mftmirr_lcn,
            mirror_records: 0,
            mft_runs: Arc::new(std::sync::Mutex::new((Vec::new(), 0))),
            upcase: default_upcase(),
            label: String::new(),
            version: (0, 0),
            volume_flags: 0,
            serial: geometry.serial,
            read_only: None,
            writer: Arc::new(std::sync::Mutex::new(write::WriteState::default())),
            clock: || 0,
        };
        fs.load_mft()?;
        fs.load_volume_information()?;
        fs.read_only = fs.why_read_only();
        Ok(fs)
    }

    /// The $MFT's runs: from record 0 (read where the boot sector says),
    /// with the fragments in its extension records.
    fn load_mft(&mut self) -> Result<(), NtfsError> {
        let cs = self.cluster_size as u64;
        let rs = self.record_size as u64;
        let records_in_place = (self.total_clusters - self.mft_lcn) * cs / rs;
        if records_in_place == 0 {
            return Err(NtfsError::NotNtfs("no room for the MFT".into()));
        }
        // Until record 0 is read, the MFT is taken to be where it starts.
        let bootstrap = vec![Run { vcn: 0, lcn: Some(self.mft_lcn), len: rs.div_ceil(cs).max(1) }];
        *self.lock_mft() = (bootstrap, rs);
        let record = self.read_record(MFT_RECORD).map_err(|e| match e {
            NtfsError::Corrupt(why) => NtfsError::NotNtfs(format!("record 0 of the MFT: {why}")),
            other => other,
        })?;
        let (header, mut attrs) = parse_attributes(&record, MFT_RECORD, self.total_clusters)?;
        if header.flags & RECORD_IN_USE == 0 {
            return Err(NtfsError::NotNtfs("the MFT's record is not in use".into()));
        }
        let data_of = |attrs: &[Attr]| -> Vec<NonResident> {
            attrs
                .iter()
                .filter(|a| a.kind == ATTR_DATA && a.name.is_empty())
                .filter_map(|a| match &a.value {
                    AttrValue::NonResident(nr) => Some(nr.clone()),
                    AttrValue::Resident(_) => None,
                })
                .collect()
        };
        let mut fragments = data_of(&attrs);
        let first = fragments.iter().find(|f| f.first_vcn == 0).cloned().ok_or_else(|| NtfsError::NotNtfs("the MFT has no data".into()))?;
        let size = first.size;
        if size < rs * 16 || first.runs.first().and_then(|r| r.lcn) != Some(self.mft_lcn) {
            return Err(NtfsError::NotNtfs("the MFT's data does not start where the boot sector says".into()));
        }
        *self.lock_mft() = (first.runs.clone(), size);
        // A fragmented MFT: the rest of its runs are in extension records,
        // which the first fragment reaches.
        if let Some(list) = attrs.iter().find(|a| a.kind == ATTR_ATTRIBUTE_LIST).cloned() {
            let entries = self.attribute_list(&list)?;
            let mut seen = BTreeSet::new();
            for entry in entries.iter().filter(|e| e.kind == ATTR_DATA && e.name.is_empty() && e.record != MFT_RECORD) {
                if !seen.insert(entry.record) {
                    continue;
                }
                // Each extension record must be reachable through the runs
                // known so far.
                let (known_runs, _) = self.lock_mft().clone();
                let known_end = known_runs.iter().map(|r| r.vcn + r.len).max().unwrap_or(0) * cs;
                if (entry.record + 1) * rs > known_end {
                    return Err(corrupt("an MFT extension record beyond the known MFT"));
                }
                let raw = self.read_record(entry.record)?;
                let (ext_header, ext_attrs) = parse_attributes(&raw, entry.record, self.total_clusters)?;
                if ext_header.base != MFT_RECORD || ext_header.flags & RECORD_IN_USE == 0 {
                    return Err(corrupt("an MFT extension record of another file"));
                }
                fragments.extend(data_of(&ext_attrs));
                attrs.extend(ext_attrs);
                fragments.sort_by_key(|f| f.first_vcn);
                fragments.dedup_by_key(|f| f.first_vcn);
                let mut runs = Vec::new();
                let mut next_vcn = 0;
                for fragment in &fragments {
                    if fragment.first_vcn != next_vcn {
                        break;
                    }
                    runs.extend_from_slice(&fragment.runs);
                    next_vcn = fragment.last_vcn.wrapping_add(1);
                }
                self.lock_mft().0 = runs;
            }
        }
        let (runs, size) = self.lock_mft().clone();
        let covered = runs.iter().map(|r| r.vcn + r.len).max().unwrap_or(0) * cs;
        if covered < size {
            return Err(corrupt("the MFT's runs do not cover its size"));
        }
        Ok(())
    }

    fn lock_mft(&self) -> std::sync::MutexGuard<'_, (Vec<Run>, u64)> {
        self.mft_runs.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn load_volume_information(&mut self) -> Result<(), NtfsError> {
        let volume = self.inode(VOLUME_RECORD)?;
        if let Some(info) = volume.stream(ATTR_VOLUME_INFORMATION, &[])?.and_then(|a| a.resident().map(<[u8]>::to_vec)) {
            self.version = (u8_at(&info, 8)?, u8_at(&info, 9)?);
            self.volume_flags = u16_at(&info, 10)?;
        } else {
            return Err(corrupt("$Volume without its information"));
        }
        if let Some(name) = volume.stream(ATTR_VOLUME_NAME, &[])?.and_then(|a| a.resident().map(<[u8]>::to_vec)) {
            let units: Vec<u16> = name.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            self.label = String::from_utf16_lossy(&units);
        }
        let upcase = self.inode(UPCASE_RECORD)?;
        if let Some(data) = upcase.stream(ATTR_DATA, &[])? {
            if data.size() == 0x20000 {
                self.upcase = Arc::new(UpCase::from_bytes(&self.read_attr(&data, 0, 0x20000)?));
            }
        }
        let mirror = self.inode(MFTMIRR_RECORD)?;
        if let Some(data) = mirror.stream(ATTR_DATA, &[])? {
            if let AttrValue::NonResident(nr) = &data.value {
                let contiguous = nr.runs.first().is_some_and(|r| r.lcn == Some(self.mftmirr_lcn) && r.len * self.cluster_size as u64 >= data.size());
                if contiguous {
                    self.mirror_records = (data.size() / self.record_size as u64).min(nr.runs[0].len * self.cluster_size as u64 / self.record_size as u64);
                }
            }
        }
        Ok(())
    }

    /// Why the volume must not be written (None: it may be).
    fn why_read_only(&self) -> Option<String> {
        if !self.volume.writable() {
            return Some("the disk cannot be written".into());
        }
        if self.version.0 != 3 || self.version.1 > 1 {
            return Some(format!("NTFS version {}.{} is not written", self.version.0, self.version.1));
        }
        if self.volume_flags & VOLUME_DIRTY != 0 {
            return Some("the volume is marked dirty (run chkdsk in Windows)".into());
        }
        if self.volume_flags & VOLUME_UNSAFE != 0 {
            return Some(format!("volume flags {:#x}", self.volume_flags));
        }
        if self.cluster_size > 64 * 1024 || self.sector_size != 512 && self.sector_size != 4096 {
            return Some("geometry the writer does not handle".into());
        }
        if self.index_block_size < 2048 {
            return Some("index blocks too small to write".into());
        }
        if self.mirror_records == 0 {
            return Some("the $MFTMirr is not where the boot sector says".into());
        }
        match self.logfile_clean() {
            Ok(true) => {}
            Ok(false) => return Some("the $LogFile is not clean (Windows was not shut down: hibernated, Fast Startup, or a crash)".into()),
            Err(error) => return Some(format!("the $LogFile cannot be read: {error}")),
        }
        if self.hibernated() {
            return Some("Windows is hibernated on it (hiberfil.sys; Fast Startup)".into());
        }
        None
    }

    /// Whether the $LogFile says nothing is left to replay: emptied (as
    /// ntfs-3g and mkntfs leave it), or a restart area marked clean.
    fn logfile_clean(&self) -> Result<bool, NtfsError> {
        let log = self.inode(LOGFILE_RECORD)?;
        let data = log.stream(ATTR_DATA, &[])?.ok_or_else(|| corrupt("$LogFile without data"))?;
        if data.size() < 8192 {
            return Err(corrupt("$LogFile too small"));
        }
        let first = self.read_attr(&data, 0, 4096)?;
        if first.iter().all(|&b| b == 0xff) {
            return Ok(true);
        }
        let mut best: Option<(u64, bool)> = None;
        let page_size = match first.get(0..4) {
            Some(b"RSTR") => u32_at(&first, 0x10)? as u64,
            _ => 4096,
        };
        if !(512..=65536).contains(&page_size) || !page_size.is_power_of_two() {
            return Ok(false);
        }
        for at in [0, page_size] {
            if at + page_size > data.size() {
                continue;
            }
            let mut page = self.read_attr(&data, at, page_size as usize)?;
            match page.get(0..4) {
                Some(b"RSTR") => {}
                Some(b"CHKD") => return Ok(false),
                _ => continue,
            }
            if apply_fixups(&mut page, b"RSTR").is_err() {
                continue;
            }
            let (major, minor) = (u16_at(&page, 0x1c)? as i16, u16_at(&page, 0x1a)? as i16);
            if !matches!((major, minor), (1, 1) | (2, 0)) {
                return Ok(false);
            }
            let area = u16_at(&page, 0x18)? as usize;
            let lsn = u64_at(&page, area)?;
            let in_use = u16_at(&page, area + 0x0c)?;
            let flags = u16_at(&page, area + 0x0e)?;
            let clean = in_use == 0xffff || flags & 0x0002 != 0;
            if best.is_none_or(|(l, _)| lsn > l) {
                best = Some((lsn, clean));
            }
        }
        Ok(best.is_some_and(|(_, clean)| clean))
    }

    /// Whether hiberfil.sys holds a hibernated (or Fast Startup) Windows.
    fn hibernated(&self) -> bool {
        let Ok((root, _)) = self.root() else { return false };
        let Ok(Some((inode, _))) = self.lookup(&root, "hiberfil.sys") else {
            return false;
        };
        let Ok(Some(data)) = inode.stream(ATTR_DATA, &[]) else { return true };
        if data.size() < 4 {
            return false;
        }
        match self.read_attr(&data, 0, 4) {
            Ok(head) => head.eq_ignore_ascii_case(b"hibr") || head.eq_ignore_ascii_case(b"wake"),
            Err(_) => true,
        }
    }

    /// Where the time put on what is written comes from (Unix seconds).
    pub fn set_clock(&mut self, clock: fn() -> u64) {
        self.clock = clock;
    }

    /// Whether files can be written.
    pub fn writable(&self) -> bool {
        self.read_only.is_none()
    }

    /// Why the volume is read-only (None: it is written).
    pub fn read_only_reason(&self) -> Option<&str> {
        self.read_only.as_deref()
    }

    pub fn volume_label(&self) -> &str {
        &self.label
    }

    /// The NTFS version (3.1 for Windows XP and later).
    pub fn version(&self) -> (u8, u8) {
        self.version
    }

    pub fn volume_flags(&self) -> u16 {
        self.volume_flags
    }

    pub fn serial_number(&self) -> u64 {
        self.serial
    }

    pub fn cluster_size(&self) -> u32 {
        self.cluster_size
    }

    pub fn record_size(&self) -> u32 {
        self.record_size
    }

    pub fn total_clusters(&self) -> u64 {
        self.total_clusters
    }

    /// The $MFT's runs (more than one: it is fragmented).
    pub fn mft_runs(&self) -> Vec<Run> {
        self.lock_mft().0.clone()
    }

    fn records(&self) -> u64 {
        self.lock_mft().1 / self.record_size as u64
    }

    /// An MFT record, its fixups undone.
    pub(crate) fn read_record(&self, number: u64) -> Result<Vec<u8>, NtfsError> {
        let (runs, size) = self.lock_mft().clone();
        let rs = self.record_size as u64;
        if number.checked_add(1).and_then(|n| n.checked_mul(rs)).is_none_or(|end| end > size) {
            return Err(corrupt("a record beyond the MFT"));
        }
        let mut record = vec![0u8; rs as usize];
        read_runs(self.volume.as_ref(), self.cluster_size as u64, &runs, number * rs, &mut record)?;
        apply_fixups(&mut record, b"FILE")?;
        // Records since Windows XP say their own number.
        if u16_at(&record, 4)? >= 0x30 && u16_at(&record, 0x16)? & RECORD_IN_USE != 0 && u32_at(&record, 0x2c)? as u64 != number & 0xffff_ffff {
            return Err(corrupt("an MFT record in the wrong place"));
        }
        Ok(record)
    }

    /// The entries of an attribute list.
    fn attribute_list(&self, list: &Attr) -> Result<Vec<ListEntry>, NtfsError> {
        if list.size() > 1 << 20 {
            return Err(corrupt("attribute list too long"));
        }
        let bytes = self.read_attr(list, 0, list.size() as usize)?;
        let mut entries = Vec::new();
        let mut at = 0usize;
        while at + 0x1a <= bytes.len() {
            let length = u16_at(&bytes, at + 4)? as usize;
            if length < 0x1a || at + length > bytes.len() {
                return Err(corrupt("attribute list entry out of bounds"));
            }
            let name_len = u8_at(&bytes, at + 6)? as usize;
            let name_offset = u8_at(&bytes, at + 7)? as usize;
            let name = if name_len == 0 { Vec::new() } else { utf16_at(&bytes[at..at + length], name_offset, name_len)? };
            entries.push(ListEntry {
                kind: u32_at(&bytes, at)?,
                name,
                record: u64_at(&bytes, at + 0x10)? & REF_MASK,
            });
            at += length;
        }
        Ok(entries)
    }

    /// The file in record `number`.
    pub(crate) fn inode(&self, number: u64) -> Result<Inode, NtfsError> {
        let record = self.read_record(number)?;
        let (header, mut attrs) = parse_attributes(&record, number, self.total_clusters)?;
        if header.flags & RECORD_IN_USE == 0 {
            return Err(NtfsError::NotFound(format!("record {number} is not in use")));
        }
        if header.base != 0 {
            return Err(corrupt("an extension record taken for a file"));
        }
        let mut extended = false;
        if let Some(list) = attrs.iter().find(|a| a.kind == ATTR_ATTRIBUTE_LIST).cloned() {
            extended = true;
            let mut seen = BTreeSet::new();
            seen.insert(number);
            for entry in self.attribute_list(&list)? {
                if !seen.insert(entry.record) {
                    continue;
                }
                if seen.len() > MAX_EXTENSION_RECORDS {
                    return Err(corrupt("too many extension records"));
                }
                let raw = self.read_record(entry.record)?;
                let (ext_header, ext_attrs) = parse_attributes(&raw, entry.record, self.total_clusters)?;
                if ext_header.flags & RECORD_IN_USE == 0 || ext_header.base != number {
                    return Err(corrupt("an extension record of another file"));
                }
                attrs.extend(ext_attrs.into_iter().filter(|a| a.kind != ATTR_ATTRIBUTE_LIST));
            }
        }
        Ok(Inode { number, sequence: header.sequence, flags: header.flags, links: header.links, attrs, extended })
    }

    /// Bytes `offset..offset + len` of an attribute's stream (zeros past
    /// what was written; compressed data decompressed).
    pub(crate) fn read_attr(&self, attr: &Attr, offset: u64, len: usize) -> Result<Vec<u8>, NtfsError> {
        let size = attr.size();
        let end = offset.checked_add(len as u64).filter(|&e| e <= size).ok_or_else(|| corrupt("read beyond a stream"))?;
        match &attr.value {
            AttrValue::Resident(data) => Ok(data[offset as usize..end as usize].to_vec()),
            AttrValue::NonResident(nr) => {
                if attr.flags & ATTR_FLAG_ENCRYPTED != 0 {
                    return Err(NtfsError::Unsupported("encrypted (EFS) file".into()));
                }
                if nr.initialized > nr.size || (nr.size > nr.allocated && nr.compression_unit == 0) {
                    return Err(corrupt("stream sizes do not agree"));
                }
                // The runs must hold what was written (checked before the
                // memory for it is taken, which may not be there: #2853).
                let covered = nr.runs.last().map(|r| r.vcn + r.len).unwrap_or(0).saturating_mul(self.cluster_size as u64);
                if covered < end.min(nr.initialized) {
                    return Err(corrupt("a stream's runs do not cover its data"));
                }
                let mut out = crate::platform::sized::whole_file(len).ok_or(NtfsError::Volume(crate::fat32::NO_MEMORY))?;
                let cs = self.cluster_size as u64;
                if attr.flags & ATTR_FLAG_COMPRESSED != 0 && nr.compression_unit != 0 {
                    self.read_compressed(nr, offset, &mut out)?;
                } else {
                    let stored_end = end.min(nr.initialized);
                    if stored_end > offset {
                        read_runs(self.volume.as_ref(), cs, &nr.runs, offset, &mut out[..(stored_end - offset) as usize])?;
                    }
                }
                // Past the initialized size reads as zeros.
                if end > nr.initialized {
                    let from = nr.initialized.saturating_sub(offset) as usize;
                    out[from.min(len)..].fill(0);
                }
                Ok(out)
            }
        }
    }

    fn read_compressed(&self, nr: &NonResident, offset: u64, out: &mut [u8]) -> Result<(), NtfsError> {
        let cs = self.cluster_size as u64;
        let unit_bytes = compression_unit_bytes(nr.compression_unit, cs)?;
        let unit_clusters = 1u64 << nr.compression_unit;
        let end = offset + out.len() as u64;
        let mut unit = offset / unit_bytes;
        while unit * unit_bytes < end {
            let first_vcn = unit * unit_clusters;
            // The unit's clusters: those stored, in order.
            let mut stored: Vec<(u64, u64)> = Vec::new();
            for run in &nr.runs {
                let from = run.vcn.max(first_vcn);
                let to = (run.vcn + run.len).min(first_vcn + unit_clusters);
                if from >= to {
                    continue;
                }
                if let Some(lcn) = run.lcn {
                    stored.push((lcn + (from - run.vcn), to - from));
                }
            }
            let stored_clusters: u64 = stored.iter().map(|s| s.1).sum();
            let data = if stored_clusters == 0 {
                vec![0u8; unit_bytes as usize]
            } else {
                let mut raw = vec![0u8; (stored_clusters * cs) as usize];
                let mut at = 0usize;
                for (lcn, count) in &stored {
                    let n = (count * cs) as usize;
                    self.volume.read_at(lcn * cs, &mut raw[at..at + n])?;
                    at += n;
                }
                if stored_clusters >= unit_clusters {
                    raw
                } else {
                    let mut plain = lznt1::decompress(&raw, unit_bytes as usize)?;
                    plain.resize(unit_bytes as usize, 0);
                    plain
                }
            };
            let unit_start = unit * unit_bytes;
            let from = offset.max(unit_start);
            let to = end.min(unit_start + unit_bytes);
            out[(from - offset) as usize..(to - offset) as usize].copy_from_slice(&data[(from - unit_start) as usize..(to - unit_start) as usize]);
            unit += 1;
        }
        Ok(())
    }

    /// A directory's index: its root and where its blocks are.
    fn directory_index(&self, dir: &Inode) -> Result<(IndexRoot, DirBlocks<'_>), NtfsError> {
        let i30: Vec<u16> = "$I30".encode_utf16().collect();
        let root_attr = dir.stream(ATTR_INDEX_ROOT, &i30)?.ok_or_else(|| NtfsError::NotADirectory(format!("record {}", dir.number)))?;
        let root = IndexRoot::parse(root_attr.resident().ok_or_else(|| corrupt("a non-resident index root"))?)?;
        if root.indexed_type != ATTR_FILE_NAME || root.collation != index::COLLATION_FILE_NAME {
            return Err(corrupt("a directory index not of file names"));
        }
        let block_size = root.block_size;
        if !block_size.is_power_of_two() || !(512..=65536).contains(&block_size) {
            return Err(corrupt("bad index block size"));
        }
        let allocation = dir.stream(ATTR_INDEX_ALLOCATION, &i30)?;
        Ok((root, DirBlocks { fs: self, allocation, block_size: block_size as usize, vcn_size: self.vcn_size(block_size) }))
    }

    /// Bytes an index VCN stands for.
    fn vcn_size(&self, block_size: u32) -> u64 {
        if block_size >= self.cluster_size { self.cluster_size as u64 } else { 512 }
    }

    /// Every entry of a directory's index.
    fn index_entries(&self, dir: &Inode) -> Result<Vec<IndexEntry>, NtfsError> {
        let (root, blocks) = self.directory_index(dir)?;
        index::walk(&root.node, &blocks)
    }

    /// The file `name` names in `dir` (by its long or its short name).
    fn lookup(&self, dir: &Inode, name: &str) -> Result<Option<(Inode, FileName)>, NtfsError> {
        let (root, blocks) = self.directory_index(dir)?;
        let units: Vec<u16> = name.encode_utf16().collect();
        let Some(entry) = index::find(&root.node, &blocks, &self.upcase, &units)? else { return Ok(None) };
        let file_name = entry.file_name()?;
        match self.inode(entry.file_ref & REF_MASK) {
            Ok(inode) if inode.sequence == (entry.file_ref >> 48) as u16 || entry.file_ref >> 48 == 0 => Ok(Some((inode, file_name))),
            Ok(_) | Err(NtfsError::NotFound(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn root(&self) -> Result<(Inode, ()), NtfsError> {
        let root = self.inode(ROOT_RECORD)?;
        if !root.is_directory() {
            return Err(corrupt("the root is not a directory"));
        }
        Ok((root, ()))
    }

    /// The file at `path`, and the name it was found by (None: the root).
    /// The file at `path` for reading: links (symbolic links and
    /// junctions) on the way are followed within the volume, the last one
    /// too when `follow_last` (`link::target`).
    pub(crate) fn resolve_following(&self, path: &str, follow_last: bool) -> Result<(Inode, Option<FileName>), NtfsError> {
        let mut parts = normalize_path(path);
        let mut hops = 0;
        'again: loop {
            let mut inode = self.root()?.0;
            let mut found = None;
            for i in 0..parts.len() {
                if !inode.is_directory() {
                    return Err(NtfsError::NotADirectory(parts[..i].join("\\")));
                }
                let Some((next, name)) = self.lookup(&inode, &parts[i])? else {
                    return Err(NtfsError::NotFound(path.to_string()));
                };
                let tag = next.reparse_tag();
                if link::is_link(tag) && (i + 1 < parts.len() || follow_last) {
                    hops += 1;
                    if hops > link::MAX_HOPS {
                        return Err(NtfsError::Corrupt(format!("{path}: too many links")));
                    }
                    let data = next.stream(ATTR_REPARSE_POINT, &[])?.ok_or_else(|| corrupt("a link without its target"))?;
                    let data = self.read_attr(&data, 0, data.size().min(16 * 1024) as usize)?;
                    let target = link::target(&data).map_err(|e| match e {
                        NtfsError::Unsupported(_) => NtfsError::ReparsePoint(parts[..=i].join("\\"), tag),
                        other => other,
                    })?;
                    let mut joined = match target {
                        link::Target::Volume(target) => target,
                        // Relative to the folder the link is in.
                        link::Target::Relative(target) => {
                            let mut base = parts[..i].to_vec();
                            base.extend(target);
                            normalize_path(&base.join("\\"))
                        }
                    };
                    joined.extend_from_slice(&parts[i + 1..]);
                    parts = joined;
                    continue 'again;
                }
                inode = next;
                found = Some(name);
            }
            return Ok((inode, found));
        }
    }

    pub(crate) fn resolve(&self, path: &str) -> Result<(Inode, Option<FileName>), NtfsError> {
        let mut inode = self.root()?.0;
        let mut found = None;
        let parts = normalize_path(path);
        for (i, part) in parts.iter().enumerate() {
            if !inode.is_directory() {
                return Err(NtfsError::NotADirectory(parts[..i].join("\\")));
            }
            let tag = inode.reparse_tag();
            if tag != 0 {
                return Err(NtfsError::ReparsePoint(parts[..i].join("\\"), tag));
            }
            let Some((next, name)) = self.lookup(&inode, part)? else {
                return Err(NtfsError::NotFound(path.to_string()));
            };
            inode = next;
            found = Some(name);
        }
        Ok((inode, found))
    }

    /// What a listing says about a file.
    fn describe(&self, inode: &Inode, name: String, short_name: String) -> NtfsEntry {
        let data = inode.stream(ATTR_DATA, &[]).ok().flatten();
        let mut entry = NtfsEntry {
            name,
            short_name,
            record: inode.number,
            directory: inode.is_directory(),
            size: if inode.is_directory() { 0 } else { data.as_ref().map(Attr::size).unwrap_or(0) },
            // What it takes on the volume (compressed and sparse files less
            // than their size).
            allocated: match data.as_ref().map(|d| &d.value) {
                Some(AttrValue::NonResident(nr)) => nr.runs.iter().filter(|r| r.lcn.is_some()).map(|r| r.len).sum::<u64>() * self.cluster_size as u64,
                Some(AttrValue::Resident(_)) => data.as_ref().map(Attr::allocated).unwrap_or(0),
                None => 0,
            },
            attributes: 0,
            created: 0,
            modified: 0,
            accessed: 0,
            changed: 0,
            nt_times: [0; 4],
            reparse_tag: inode.reparse_tag(),
            links: inode.links,
        };
        if let Some(si) = inode.standard() {
            let at = |o: usize| u64_at(si, o).unwrap_or(0);
            entry.created = unix_time(at(0));
            entry.modified = unix_time(at(8));
            entry.changed = unix_time(at(0x10));
            entry.accessed = unix_time(at(0x18));
            entry.nt_times = [at(0), at(8), at(0x10), at(0x18)];
            entry.attributes = u32_at(si, 0x20).unwrap_or(0);
        } else if let Some(name) = inode.file_names().first() {
            entry.created = unix_time(name.created);
            entry.modified = unix_time(name.modified);
            entry.changed = unix_time(name.changed);
            entry.accessed = unix_time(name.accessed);
            entry.nt_times = [name.created, name.modified, name.changed, name.accessed];
            entry.attributes = name.flags & 0xffff;
        }
        if entry.directory {
            entry.attributes |= FILE_ATTRIBUTE_DIRECTORY;
        }
        if entry.reparse_tag != 0 {
            entry.attributes |= FILE_ATTRIBUTE_REPARSE_POINT;
        }
        entry
    }

    /// What an index key alone says (when its record cannot be read).
    fn describe_key(&self, file_ref: u64, name: &FileName, short_name: String) -> NtfsEntry {
        let directory = name.flags & FILE_NAME_INDEX_PRESENT != 0;
        NtfsEntry {
            name: name.name_string(),
            short_name,
            record: file_ref & REF_MASK,
            directory,
            size: if directory { 0 } else { name.size },
            allocated: name.allocated,
            attributes: (name.flags & 0xffff) | if directory { FILE_ATTRIBUTE_DIRECTORY } else { 0 },
            created: unix_time(name.created),
            modified: unix_time(name.modified),
            accessed: unix_time(name.accessed),
            changed: unix_time(name.changed),
            nt_times: [name.created, name.modified, name.changed, name.accessed],
            reparse_tag: name.reparse,
            links: 1,
        }
    }

    /// A directory's files: long names (DOS-only duplicates hidden, their
    /// names given as the short names), the volume's metafiles left out of
    /// the root.
    pub fn list(&self, path: &str) -> Result<Vec<NtfsEntry>, NtfsError> {
        let (dir, _) = self.resolve_following(path, true)?;
        if !dir.is_directory() {
            return Err(NtfsError::NotADirectory(path.to_string()));
        }
        let tag = dir.reparse_tag();
        if tag != 0 {
            return Err(NtfsError::ReparsePoint(path.to_string(), tag));
        }
        let entries = self.index_entries(&dir)?;
        let mut keyed = Vec::with_capacity(entries.len());
        let mut short_names: BTreeMap<u64, String> = BTreeMap::new();
        for entry in entries {
            let Ok(name) = entry.file_name() else { continue };
            if name.parent & REF_MASK != dir.number {
                continue;
            }
            if name.namespace == NAMESPACE_DOS {
                short_names.insert(entry.file_ref, name.name_string());
                continue;
            }
            keyed.push((entry.file_ref, name));
        }
        let mut out = Vec::with_capacity(keyed.len());
        for (file_ref, name) in keyed {
            let number = file_ref & REF_MASK;
            if dir.number == ROOT_RECORD && (number < FIRST_USER_RECORD && name.name.first() == Some(&(b'$' as u16)) || number == ROOT_RECORD) {
                continue;
            }
            let short_name = if name.namespace == NAMESPACE_WIN32_AND_DOS { name.name_string() } else { short_names.get(&file_ref).cloned().unwrap_or_default() };
            match self.inode(number) {
                Ok(inode) if inode.sequence == (file_ref >> 48) as u16 || file_ref >> 48 == 0 => out.push(self.describe(&inode, name.name_string(), short_name)),
                // A stale entry (the file was deleted): not listed.
                Ok(_) | Err(NtfsError::NotFound(_)) => {}
                Err(_) => out.push(self.describe_key(file_ref, &name, short_name)),
            }
        }
        Ok(out)
    }

    /// The entry at `path` (the root is a directory with no name).
    pub fn entry(&self, path: &str) -> Result<NtfsEntry, NtfsError> {
        if let Some((file, stream)) = split_stream(path) {
            let (inode, _) = self.resolve_following(file, true)?;
            let data = inode.stream(ATTR_DATA, &stream)?.ok_or_else(|| NtfsError::NotFound(path.to_string()))?;
            let mut entry = self.entry(file)?;
            entry.name = path.rsplit(['\\', '/']).next().unwrap_or(path).to_string();
            entry.short_name.clear();
            entry.size = data.size();
            return Ok(entry);
        }
        let (inode, found) = self.resolve_following(path, false)?;
        let Some(found) = found else {
            return Ok(self.describe(&inode, String::new(), String::new()));
        };
        // The long name, even when the path gave the short one.
        let names = inode.file_names();
        let in_parent: Vec<&FileName> = names.iter().filter(|n| n.parent & REF_MASK == found.parent & REF_MASK).collect();
        let long = if found.namespace == NAMESPACE_DOS {
            in_parent.iter().find(|n| n.namespace != NAMESPACE_DOS).map(|n| n.name_string()).unwrap_or_else(|| found.name_string())
        } else {
            found.name_string()
        };
        let short = in_parent.iter().find(|n| n.namespace == NAMESPACE_DOS || n.namespace == NAMESPACE_WIN32_AND_DOS).map(|n| n.name_string()).unwrap_or_default();
        Ok(self.describe(&inode, long, short))
    }

    /// A name the file in record `number` has now (`/folder/name`, a long
    /// name rather than a DOS alias), whichever of its hard links: its
    /// names are in its record, each with its folder's. None if the
    /// record is no file now (its last name deleted), or is the root
    /// (#1240).
    pub fn name_of(&self, number: u64) -> Result<Option<String>, NtfsError> {
        let mut parts = Vec::new();
        let (mut record, mut sequence) = (number, 0u16);
        while record != ROOT_RECORD {
            if parts.len() > 512 {
                return Err(corrupt("a folder within itself"));
            }
            let inode = match self.inode(record) {
                Ok(inode) => inode,
                Err(NtfsError::NotFound(_)) => return Ok(None),
                Err(error) => return Err(error),
            };
            // (A folder's record given to another file since.)
            if sequence != 0 && inode.sequence != sequence {
                return Ok(None);
            }
            let names = inode.file_names();
            let Some(name) = names.iter().find(|n| n.namespace != NAMESPACE_DOS).or(names.first()) else { return Ok(None) };
            parts.push(name.name_string());
            (record, sequence) = (name.parent & REF_MASK, (name.parent >> 48) as u16);
        }
        if parts.is_empty() {
            return Ok(None);
        }
        parts.reverse();
        Ok(Some(format!("/{}", parts.join("/"))))
    }

    /// A file's contents (its unnamed data stream).
    pub fn read_file(&self, path: &str) -> Result<Vec<u8>, NtfsError> {
        if let Some((file, stream)) = split_stream(path) {
            let (inode, _) = self.resolve_following(file, true)?;
            let data = inode.stream(ATTR_DATA, &stream)?.ok_or_else(|| NtfsError::NotFound(path.to_string()))?;
            if data.size() > MAX_READ {
                return Err(NtfsError::TooLarge(data.size()));
            }
            return self.read_attr(&data, 0, data.size() as usize);
        }
        let (inode, _) = self.resolve_following(path, true)?;
        if inode.is_directory() {
            return Err(NtfsError::IsADirectory(path.to_string()));
        }
        let tag = inode.reparse_tag();
        let Some(data) = inode.stream(ATTR_DATA, &[])? else {
            if tag != 0 {
                return Err(NtfsError::ReparsePoint(path.to_string(), tag));
            }
            return Ok(Vec::new());
        };
        if data.size() > MAX_READ {
            return Err(NtfsError::TooLarge(data.size()));
        }
        if tag == wof::IO_REPARSE_TAG_WOF {
            return self.read_wof(&inode, &data, 0, data.size() as usize);
        }
        // Name surrogates (links, junctions) are not followed; other tags
        // (deduplicated files, say) keep data elsewhere.
        if tag != 0 && (tag & 0x2000_0000 != 0 || data.size() == 0) {
            return Err(NtfsError::ReparsePoint(path.to_string(), tag));
        }
        self.read_attr(&data, 0, data.size() as usize)
    }

    /// Part of a file Windows compressed with WOF (its unnamed stream is
    /// sparse and holds nothing: the data is in `WofCompressedData`).
    fn read_wof(&self, inode: &Inode, data: &Attr, offset: u64, len: usize) -> Result<Vec<u8>, NtfsError> {
        let reparse = inode.stream(ATTR_REPARSE_POINT, &[])?.ok_or_else(|| corrupt("a reparse point without its data"))?;
        let reparse = self.read_attr(&reparse, 0, reparse.size().min(1024) as usize)?;
        let algorithm = wof::algorithm(&reparse)?;
        let name: Vec<u16> = wof::STREAM.encode_utf16().collect();
        let stream = inode.stream(ATTR_DATA, &name)?.ok_or_else(|| corrupt("a WOF compressed file without its compressed data"))?;
        if stream.size() > MAX_READ {
            return Err(NtfsError::TooLarge(stream.size()));
        }
        let compressed = self.read_attr(&stream, 0, stream.size() as usize)?;
        wof::read(&compressed, data.size(), algorithm, offset, len)
    }

    /// Part of a file: up to `len` bytes from `offset`.
    pub fn read_file_at(&self, path: &str, offset: u64, len: usize) -> Result<Vec<u8>, NtfsError> {
        let (inode, _) = self.resolve_following(path, true)?;
        if inode.is_directory() {
            return Err(NtfsError::IsADirectory(path.to_string()));
        }
        let Some(data) = inode.stream(ATTR_DATA, &[])? else { return Ok(Vec::new()) };
        let len = (len as u64).min(data.size().saturating_sub(offset)) as usize;
        if len == 0 {
            return Ok(Vec::new());
        }
        if inode.reparse_tag() == wof::IO_REPARSE_TAG_WOF {
            return self.read_wof(&inode, &data, offset, len);
        }
        self.read_attr(&data, offset, len)
    }
}

/// An attribute list entry: which record holds an attribute.
#[derive(Clone, Debug)]
struct ListEntry {
    kind: u32,
    name: Vec<u16>,
    record: u64,
}

/// A directory's index blocks, read from its $INDEX_ALLOCATION.
struct DirBlocks<'a> {
    fs: &'a NtfsFileSystem,
    allocation: Option<Attr>,
    block_size: usize,
    vcn_size: u64,
}

impl Blocks for DirBlocks<'_> {
    fn node(&self, vcn: u64) -> Result<Node, NtfsError> {
        let allocation = self.allocation.as_ref().ok_or_else(|| corrupt("an index child without index blocks"))?;
        let offset = vcn.checked_mul(self.vcn_size).filter(|&o| o + self.block_size as u64 <= allocation.size()).ok_or_else(|| corrupt("an index child beyond the index blocks"))?;
        let mut block = self.fs.read_attr(allocation, offset, self.block_size)?;
        index::parse_block(&mut block, vcn)
    }
}

/// The bytes of a compression unit of 2^`unit` clusters of `cs` bytes.
/// Windows compresses in units of 16 clusters of at most 4 KiB; a unit of
/// 2^16 clusters, which the record's byte allows, was 256 MiB of buffers
/// three times over for each unit read (#352).
fn compression_unit_bytes(unit: u8, cs: u64) -> Result<u64, NtfsError> {
    if cs > 4096 {
        return Err(NtfsError::Unsupported("compression with clusters over 4 KiB".into()));
    }
    if unit != 4 {
        return Err(NtfsError::Unsupported(format!("compression units of 2^{unit} clusters")));
    }
    Ok(cs << unit)
}
