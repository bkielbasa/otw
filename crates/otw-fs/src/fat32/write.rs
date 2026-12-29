//! Writing a FAT32 volume: files made, replaced, removed and renamed,
//! directories made.
//!
//! Each change writes in an order that keeps the volume readable at every
//! step: a file's new clusters are filled and chained before its directory
//! entry points at them, and its old ones are freed only after (on a
//! volume without room for both, a replaced file's new contents go into
//! its own clusters instead: `replace_in_place`). A file changed by its
//! open handles is changed where it is (`write_parts`, #1806), each sector
//! old or new at every step. One writer
//! at a time (`WriteState`); readers do not wait.

#[allow(unused_imports)]
use crate::platform as std;
use crate::platform::filetime;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{
    collections::BTreeMap,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use super::{
    normalize_path, short_name_checksum, Fat32Entry, Fat32Error, Fat32FileSystem, Volume,
    DIR_ENTRY_SIZE, END_OF_CHAIN, LFN_OFFSETS,
};

/// What writers share.
#[derive(Default)]
pub(super) struct WriteState {
    /// Where to look for a free cluster first.
    next_free: u32,
    /// Whether the FSInfo sector's free count was marked unknown (it is
    /// not kept up to date).
    fsinfo_cleared: bool,
    /// Free clusters promised to files that grew in memory and are not
    /// written back yet (`Fat32FileSystem::promise`, #1834): kept back
    /// from every other promise.
    promised: u64,
}

/// The writer's state while it writes: the directories it changes are
/// forgotten, and not kept again until it is done (see `Directories`).
pub(super) struct Writing<'a> {
    state: std::sync::MutexGuard<'a, WriteState>,
    directories: &'a std::sync::Mutex<super::Directories>,
}

impl core::ops::Deref for Writing<'_> {
    type Target = WriteState;
    fn deref(&self) -> &WriteState {
        &self.state
    }
}

impl core::ops::DerefMut for Writing<'_> {
    fn deref_mut(&mut self) -> &mut WriteState {
        &mut self.state
    }
}

impl Writing<'_> {
    /// The directory whose first cluster is `cluster` is about to change
    /// (its entries, or its clusters given back): forgotten until the
    /// write is done.
    fn changing(&self, cluster: u32) {
        let mut directories = self.directories.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        directories.changing.insert(cluster);
        directories.by_cluster.remove(&cluster);
        directories.generation += 1;
    }
}

impl Drop for Writing<'_> {
    fn drop(&mut self) {
        let mut directories = self.directories.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let changed = core::mem::take(&mut directories.changing);
        for cluster in changed {
            directories.by_cluster.remove(&cluster);
        }
        directories.generation += 1;
    }
}

/// Where an entry is in its directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Place {
    /// The index of its short entry among the directory's slots.
    pub slot: u32,
    /// How many long-name slots come right before it.
    pub lfn_slots: u32,
}

/// An image in memory that can be written (tests, or a volume built in
/// memory).
pub struct MemoryVolume(std::sync::Mutex<Vec<u8>>);

impl MemoryVolume {
    pub fn new(image: Vec<u8>) -> Self {
        Self(std::sync::Mutex::new(image))
    }

    /// The image as it is now.
    pub fn image(&self) -> Vec<u8> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }
}

impl Volume for MemoryVolume {
    fn size(&self) -> u64 {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len() as u64
    }

    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<(), Fat32Error> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).read_at(offset, buffer)
    }

    fn writable(&self) -> bool {
        true
    }

    fn write_at(&self, offset: u64, data: &[u8]) -> Result<(), Fat32Error> {
        let mut image = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let end = offset
            .checked_add(data.len() as u64)
            .filter(|&end| end <= image.len() as u64)
            .ok_or(Fat32Error::OutOfBounds(offset, data.len()))?;
        image[offset as usize..end as usize].copy_from_slice(data);
        Ok(())
    }
}

/// Unix time of a FAT date and time (0 for none).
pub(super) fn unix_time(date: u16, time: u16) -> u64 {
    if date == 0 {
        return 0;
    }
    let year = 1980 + (date >> 9) as i64;
    let month = ((date >> 5) & 0xF).clamp(1, 12) as i64;
    let day = (date & 0x1F).max(1) as i64;
    // Days since 1970 (Howard Hinnant's days_from_civil).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let seconds = (time >> 11) as i64 * 3600 + ((time >> 5) & 0x3F) as i64 * 60 + (time & 0x1F) as i64 * 2;
    (days * 86400 + seconds).max(0) as u64
}

/// The FAT date and time of a Unix time (1980-01-01 for earlier ones).
pub(super) fn fat_time(unix: u64) -> (u16, u16) {
    let days = (unix / 86400) as i64;
    let seconds = unix % 86400;
    // civil_from_days.
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    if !(1980..=2107).contains(&year) {
        return (if year < 1980 { 0x21 } else { 0xFF9F }, 0);
    }
    let date = (((year - 1980) as u16) << 9) | ((month as u16) << 5) | day as u16;
    let time = (((seconds / 3600) as u16) << 11) | ((((seconds / 60) % 60) as u16) << 5) | ((seconds % 60) / 2) as u16;
    (date, time)
}

/// A short entry's creation time (Unix milliseconds, to its 10 ms) and
/// last access date (Unix time of that day's midnight); 0 for one not
/// said.
pub(super) fn entry_times(raw: &[u8]) -> (u64, u64) {
    let field = |at: usize| u16::from_le_bytes([raw[at], raw[at + 1]]);
    let created = unix_time(field(16), field(14));
    // (The creation time's 10 ms units past its even second: 0 to 199.)
    let created_ms = if created == 0 { 0 } else { created * 1000 + u64::from(raw[13].min(199)) * 10 };
    (created_ms, unix_time(field(18), 0))
}

/// FAT's own times for the ones Windows' FAT driver (fastfat) stores, from
/// FILETIMEs (100 ns since 1601): the last write time rounded up to its 2
/// seconds (FatNtTimeToFatTime with rounding: a time 100 ns past an even
/// second is the next one), the creation time down to its 10 ms (date,
/// time and the 10 ms units past an even second), the last access time's
/// date alone. Before 1980 is 1980-01-01.
pub(super) fn fat_write_time(filetime: u64) -> (u16, u16) {
    let after = filetime.saturating_sub(filetime::UNIX_EPOCH);
    fat_time(after.div_ceil(2 * filetime::PER_SECOND) * 2)
}

pub(super) fn fat_creation_time(filetime: u64) -> (u16, u16, u8) {
    let after = filetime.saturating_sub(filetime::UNIX_EPOCH);
    let seconds = after / filetime::PER_SECOND;
    let (date, time) = fat_time(seconds);
    // (Clamped to 1980 or 2107: no part-second past it.)
    let tenths = if unix_time(date, time) == seconds - seconds % 2 { (seconds % 2 * 100 + after % filetime::PER_SECOND / 100_000) as u8 } else { 0 };
    (date, time, tenths)
}

/// 1979-12-31 00:00, 1980-01-01 00:00 and 2108-01-01 00:00 (UTC) as
/// FILETIMEs.
const DEC_31_1979: u64 = 0x01a8_e6d6_b76b_c000;
const JAN_1_1980: u64 = 0x01a8_e79f_e1d5_8000;
const JAN_1_2108: u64 = 0x0238_68b8_6803_c000;

/// Whether FAT keeps `filetime` as Windows' FAT driver decides it
/// (FatSetBasicInfo, #784): from 1980 to 2107 (the write time once
/// rounded up to its 2 seconds, `round_up`), or on 1979-12-31, which is
/// set as 1980-01-01 00:00; any other time is refused
/// (STATUS_INVALID_PARAMETER) and nothing of the entry changes.
pub(super) fn fat_keeps(filetime: u64, round_up: bool) -> Result<(), Fat32Error> {
    let rounded = if round_up { filetime.saturating_add(2 * filetime::PER_SECOND - 1) } else { filetime };
    if (JAN_1_1980..JAN_1_2108).contains(&rounded) || (DEC_31_1979..JAN_1_1980).contains(&filetime) {
        Ok(())
    } else {
        Err(Fat32Error::TimeOutOfRange(filetime))
    }
}

pub(super) fn fat_access_date(filetime: u64) -> u16 {
    fat_time(filetime.saturating_sub(filetime::UNIX_EPOCH) / filetime::PER_SECOND).0
}

/// Characters a short name may hold besides letters and digits.
const SHORT_EXTRA: &[u8] = b"$%'-_@~`!(){}^#&";

fn short_char(c: u8) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit() || SHORT_EXTRA.contains(&c)
}

/// A name as it is in a short entry, if it is one as given (upper case,
/// 8.3, nothing a short name cannot hold): it then needs no long name.
fn exact_short_name(name: &str) -> Option<[u8; 11]> {
    let bytes = name.as_bytes();
    let (base, extension) = match name.rfind('.') {
        Some(dot) => (&bytes[..dot], &bytes[dot + 1..]),
        None => (bytes, &[][..]),
    };
    if base.is_empty() || base.len() > 8 || extension.len() > 3 || (name.contains('.') && extension.is_empty()) {
        return None;
    }
    if !base.iter().chain(extension).all(|&c| short_char(c)) {
        return None;
    }
    let mut raw = [b' '; 11];
    raw[..base.len()].copy_from_slice(base);
    raw[8..8 + extension.len()].copy_from_slice(extension);
    Some(raw)
}

/// The short name for `name` that no entry in `taken` has: the name in
/// capitals when it is 8.3 in any case (`ReadMe.txt` is `README.TXT`),
/// else `BASE~N.EXT` as `filesystem::short_names` makes it on a drive
/// that keeps none (one generator for both: what a program is told a
/// file's 8.3 name is on the host is what it would be here).
fn generated_short_name(name: &str, taken: &[[u8; 11]]) -> Result<[u8; 11], Fat32Error> {
    let raw_of = |short: &str| -> [u8; 11] {
        let (base, extension) = short.split_once('.').unwrap_or((short, ""));
        let mut raw = [b' '; 11];
        raw[..base.len().min(8)].copy_from_slice(&base.as_bytes()[..base.len().min(8)]);
        raw[8..8 + extension.len().min(3)].copy_from_slice(&extension.as_bytes()[..extension.len().min(3)]);
        raw
    };
    if crate::filesystem::fits_short(name) {
        let raw = raw_of(&name.to_ascii_uppercase());
        if !taken.contains(&raw) {
            return Ok(raw);
        }
    }
    let (base, extension) = crate::filesystem::short_basis(name);
    let base = if base.is_empty() { "FILE".to_string() } else { base };
    for n in 1..1_000_000u32 {
        let raw = raw_of(&crate::filesystem::numbered_short_name(&base, &extension, n));
        if !taken.contains(&raw) {
            return Ok(raw);
        }
    }
    Err(Fat32Error::Full)
}

/// The directory slots an entry named `name` takes at most: its long
/// name's and its short one.
pub fn slots_for_name(name: &str) -> u32 {
    if exact_short_name(name).is_some() {
        1
    } else {
        1 + name.encode_utf16().count().div_ceil(13) as u32
    }
}

fn valid_name(name: &str) -> Result<(), Fat32Error> {
    let bad = name.is_empty()
        || name == "."
        || name == ".."
        || name.encode_utf16().count() > 255
        || name.ends_with(' ')
        || name.chars().any(|c| (c as u32) < 0x20 || "\"*/:<>?\\|".contains(c));
    if bad {
        Err(Fat32Error::InvalidName(name.to_string()))
    } else {
        Ok(())
    }
}

/// The slots of an entry: its long name's (last part first), then the
/// short one (`short` holds all but the name).
fn entry_slots(name: &str, short_name: [u8; 11], short: &[u8; 32], needs_long: bool) -> Vec<[u8; 32]> {
    let mut slots = Vec::new();
    if needs_long {
        let units: Vec<u16> = name.encode_utf16().collect();
        let count = units.len().div_ceil(13);
        let checksum = short_name_checksum(&short_name);
        for ordinal in (1..=count).rev() {
            let mut slot = [0u8; 32];
            slot[0] = ordinal as u8 | if ordinal == count { 0x40 } else { 0 };
            slot[11] = 0x0F;
            slot[13] = checksum;
            for (i, &offset) in LFN_OFFSETS.iter().enumerate() {
                let at = (ordinal - 1) * 13 + i;
                let unit = match at.cmp(&units.len()) {
                    core::cmp::Ordering::Less => units[at],
                    core::cmp::Ordering::Equal => 0,
                    core::cmp::Ordering::Greater => 0xFFFF,
                };
                slot[offset..offset + 2].copy_from_slice(&unit.to_le_bytes());
            }
            slots.push(slot);
        }
    }
    let mut entry = *short;
    entry[..11].copy_from_slice(&short_name);
    slots.push(entry);
    slots
}

/// A short entry (all but its name) for a new file or directory.
fn new_short_entry(attributes: u8, cluster: u32, size: u32, (date, time): (u16, u16)) -> [u8; 32] {
    let mut entry = [0u8; 32];
    entry[11] = attributes;
    entry[14..16].copy_from_slice(&time.to_le_bytes());
    entry[16..18].copy_from_slice(&date.to_le_bytes());
    entry[18..20].copy_from_slice(&date.to_le_bytes());
    entry[22..24].copy_from_slice(&time.to_le_bytes());
    entry[24..26].copy_from_slice(&date.to_le_bytes());
    set_entry_cluster(&mut entry, cluster);
    entry[28..32].copy_from_slice(&size.to_le_bytes());
    entry
}

fn set_entry_cluster(entry: &mut [u8], cluster: u32) {
    entry[20..22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
    entry[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
}

/// An entry found by path, with what a change needs.
struct Found {
    entry: Fat32Entry,
    place: Place,
    /// The directory it is in.
    parent: u32,
}

impl Fat32FileSystem {
    fn cluster_bytes(&self) -> usize {
        self.sectors_per_cluster as usize * self.bytes_per_sector as usize
    }

    fn lock_writer(&self) -> Result<Writing<'_>, Fat32Error> {
        if !self.volume.writable() {
            return Err(Fat32Error::ReadOnly);
        }
        let state = self.writer.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut state = Writing { state, directories: &self.directories };
        if !state.fsinfo_cleared {
            state.fsinfo_cleared = true;
            // Free count and next free cluster: unknown (others count).
            if self.fsinfo_sector != 0 {
                let at = self.fsinfo_sector as u64 * self.bytes_per_sector as u64;
                let mut sector = vec![0u8; 512];
                self.volume.read_at(at, &mut sector)?;
                if sector[0..4] == 0x41615252u32.to_le_bytes() {
                    self.volume.write_at(at + 488, &[0xFF; 8])?;
                }
            }
        }
        Ok(state)
    }

    /// A directory's cluster by path components.
    fn directory_cluster(&self, components: &[String], path: &str) -> Result<u32, Fat32Error> {
        if components.is_empty() {
            return Ok(self.root_cluster);
        }
        let entry = self.resolve(components)?;
        if !entry.is_directory() {
            return Err(Fat32Error::NotADirectory(path.to_string()));
        }
        Ok(entry.cluster)
    }

    /// The entry named `name` in a directory, if there is one.
    fn find_in(&self, directory: u32, name: &str) -> Result<Option<Found>, Fat32Error> {
        Ok(self
            .read_directory_at(directory)?
            .iter()
            .find(|(e, _)| e.name != "." && e.name != ".." && (crate::filesystem::same_name(&e.name, name) || e.short_name.eq_ignore_ascii_case(name)))
            .map(|(entry, place)| Found { entry: entry.clone(), place: *place, parent: directory }))
    }

    /// The entry at `path` (not the root).
    fn find(&self, path: &str) -> Result<Found, Fat32Error> {
        let components = normalize_path(path);
        let Some((name, parents)) = components.split_last() else {
            return Err(Fat32Error::InvalidName(path.to_string()));
        };
        let parent = self.directory_cluster(parents, path)?;
        self.find_in(parent, name)?.ok_or_else(|| Fat32Error::NotFound(name.clone()))
    }

    // ── The FAT ──

    /// Set FAT entries (every copy), a sector run at a time.
    fn set_fat(&self, changes: &[(u32, u32)]) -> Result<(), Fat32Error> {
        let sector = self.bytes_per_sector as u64;
        let fat_start = self.reserved_sectors as u64 * sector;
        let mut sectors: BTreeMap<u64, Vec<u8>> = BTreeMap::new();
        for &(cluster, value) in changes {
            if cluster < 2 || cluster >= self.cluster_count + 2 {
                return Err(Fat32Error::InvalidCluster(cluster));
            }
            let byte = cluster as u64 * 4;
            let index = byte / sector;
            if !sectors.contains_key(&index) {
                let mut data = vec![0u8; sector as usize];
                self.volume.read_at(fat_start + index * sector, &mut data)?;
                sectors.insert(index, data);
            }
            let data = sectors.get_mut(&index).unwrap();
            let within = (byte % sector) as usize;
            let old = u32::from_le_bytes(data[within..within + 4].try_into().unwrap());
            // The top four bits are reserved: kept.
            let new = (old & 0xF000_0000) | (value & 0x0FFF_FFFF);
            data[within..within + 4].copy_from_slice(&new.to_le_bytes());
        }
        // Runs of neighbouring sectors, each written once to each FAT.
        let mut runs: Vec<(u64, Vec<u8>)> = Vec::new();
        for (index, data) in sectors {
            match runs.last_mut() {
                Some((first, bytes)) if *first + bytes.len() as u64 / sector == index => bytes.extend_from_slice(&data),
                _ => runs.push((index, data)),
            }
        }
        for fat in 0..self.fat_count as u64 {
            let base = fat_start + fat * self.fat_sectors as u64 * sector;
            for (index, bytes) in &runs {
                self.volume.write_at(base + index * sector, bytes)?;
            }
        }
        Ok(())
    }

    /// Whether a file `from` bytes long on the volume can be made `to`
    /// bytes long (#1828): FAT32 holds no file of 4 GiB or more, and the
    /// clusters it needs more must be free (looked for from where the next
    /// is taken, no further than that many are found). Windows' FAT takes
    /// the clusters when the size is set, and refuses one it cannot hold
    /// then (STATUS_DISK_FULL: fastfat's FatSetEndOfFileInfo, in
    /// Microsoft's driver samples); here they are taken when the file is
    /// written back, and asked about when it is set. Clusters promised to
    /// other files (`promise`) are not free for it.
    pub fn can_grow(&self, from: u64, to: u64) -> Result<bool, Fat32Error> {
        if to > u32::MAX as u64 {
            return Ok(false);
        }
        let more = self.clusters_between(from, to);
        if more == 0 {
            return Ok(true);
        }
        let state = self.writer.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.has_free(&state, state.promised + more)
    }

    /// The clusters a file `to` bytes long takes beyond one `from` bytes
    /// long (none if it is not longer). Added up over neighbouring spans
    /// they are the clusters of the whole span: what `promise` keeps for
    /// a file grown a span at a time `unpromise` gives back a span at a
    /// time.
    fn clusters_between(&self, from: u64, to: u64) -> u64 {
        let cluster = self.cluster_size() as u64;
        to.div_ceil(cluster).saturating_sub(from.div_ceil(cluster))
    }

    /// Room for a file `from` bytes long (on the volume, or as far as
    /// promised already) to grow to `to` bytes, promised (#1834): the
    /// clusters it needs more must be free beyond those promised to other
    /// files already, and are then kept back from every later promise
    /// until `unpromise` gives them back (the file written back, which
    /// took them, or cut or deleted). Windows' FAT takes the clusters at
    /// the write that needs them (fastfat's FatCommonWrite calls
    /// FatAddFileAllocation before it writes, and the write fails with
    /// STATUS_DISK_FULL, nothing written, when there are not enough);
    /// here the file's changes are held in memory and its clusters taken
    /// when it is written back, so they are promised at the write, and
    /// two files cannot both be given the last free space. Where the
    /// promise reaches (`to` rounded up to whole clusters: a file growing
    /// a line at a time asks again only past it), or None (nothing
    /// promised) when there is no room, or the file would be 4 GiB or
    /// more.
    pub fn promise(&self, from: u64, to: u64) -> Result<Option<u64>, Fat32Error> {
        if to > u32::MAX as u64 {
            return Ok(None);
        }
        let cluster = self.cluster_size() as u64;
        let reach = to.div_ceil(cluster) * cluster;
        let more = self.clusters_between(from, to);
        if more == 0 {
            return Ok(Some(reach));
        }
        let mut state = self.writer.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !self.has_free(&state, state.promised + more)? {
            return Ok(None);
        }
        state.promised += more;
        Ok(Some(reach))
    }

    /// Give back what `promise` kept for a file between `from` and `to`
    /// bytes long.
    pub fn unpromise(&self, from: u64, to: u64) {
        let less = self.clusters_between(from, to);
        if less > 0 {
            let mut state = self.writer.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            state.promised = state.promised.saturating_sub(less);
        }
    }

    /// The clusters promised to files now (`promise`).
    pub fn promised_clusters(&self) -> u64 {
        self.writer.lock().unwrap_or_else(std::sync::PoisonError::into_inner).promised
    }

    /// Whether `count` clusters are free (not marked used), looked for as
    /// `free_clusters` looks (from where the next is taken, then from the
    /// start), no further than that many are found, none taken.
    fn has_free(&self, state: &WriteState, count: u64) -> Result<bool, Fat32Error> {
        if count == 0 {
            return Ok(true);
        }
        if count > self.cluster_count as u64 {
            return Ok(false);
        }
        let last = self.cluster_count + 2;
        let start = state.next_free.clamp(2, last - 1);
        let fat_start = self.reserved_sectors as u64 * self.bytes_per_sector as u64;
        const CHUNK: u32 = 16 * 1024;
        let mut found = 0u64;
        for (from, to) in [(start, last), (2, start)] {
            let mut cluster = from;
            while cluster < to {
                let n = CHUNK.min(to - cluster);
                let mut data = vec![0u8; n as usize * 4];
                self.volume.read_at(fat_start + cluster as u64 * 4, &mut data)?;
                found += data.chunks_exact(4).filter(|entry| u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]]) & 0x0FFF_FFFF == 0).count() as u64;
                if found >= count {
                    return Ok(true);
                }
                cluster += n;
            }
        }
        Ok(false)
    }

    /// `count` free clusters (not yet marked used) for what no promise
    /// kept room for (#1848): a directory that grows, a new folder, a file
    /// written whole while no handle holds it, a rename's new entry. The
    /// clusters promised to files held in memory (`promise`) stay free for
    /// their write-back: Err(Full) when fewer than `count` are free beyond
    /// them.
    fn free_clusters(&self, state: &mut WriteState, count: usize) -> Result<Vec<u32>, Fat32Error> {
        if count > 0 && state.promised > 0 && !self.has_free(state, state.promised + count as u64)? {
            return Err(Fat32Error::Full);
        }
        self.promised_free_clusters(state, count)
    }

    /// `count` free clusters (not yet marked used) for a held file's
    /// write-back (`write_parts`, `write_back_file`), whose growth was
    /// promised: it may take the clusters promised, which its write-back
    /// is what they were kept for (its promise is given back once it is
    /// written, `unpromise`).
    fn promised_free_clusters(&self, state: &mut WriteState, count: usize) -> Result<Vec<u32>, Fat32Error> {
        let mut found = Vec::with_capacity(count);
        if count == 0 {
            return Ok(found);
        }
        let last = self.cluster_count + 2;
        let start = state.next_free.clamp(2, last - 1);
        let fat_start = self.reserved_sectors as u64 * self.bytes_per_sector as u64;
        const CHUNK: u32 = 16 * 1024;
        // From the hint to the end, then from the start to the hint.
        for (from, to) in [(start, last), (2, start)] {
            let mut cluster = from;
            while cluster < to {
                let n = CHUNK.min(to - cluster);
                let mut data = vec![0u8; n as usize * 4];
                self.volume.read_at(fat_start + cluster as u64 * 4, &mut data)?;
                for (i, entry) in data.chunks_exact(4).enumerate() {
                    if u32::from_le_bytes(entry.try_into().unwrap()) & 0x0FFF_FFFF == 0 {
                        found.push(cluster + i as u32);
                        if found.len() == count {
                            state.next_free = cluster + i as u32 + 1;
                            return Ok(found);
                        }
                    }
                }
                cluster += n;
            }
        }
        Err(Fat32Error::Full)
    }

    /// Mark clusters as a chain, in order.
    fn chain(&self, clusters: &[u32]) -> Result<(), Fat32Error> {
        let changes: Vec<(u32, u32)> = clusters
            .iter()
            .enumerate()
            .map(|(i, &c)| (c, clusters.get(i + 1).copied().unwrap_or(END_OF_CHAIN)))
            .collect();
        self.set_fat(&changes)
    }

    /// Give a chain's clusters back (a directory's too: it is forgotten).
    fn free_chain(&self, state: &mut Writing<'_>, first: u32) -> Result<(), Fat32Error> {
        if first < 2 {
            return Ok(());
        }
        state.changing(first);
        self.forget_chain(first);
        let clusters = self.cluster_chain(first)?;
        let changes: Vec<(u32, u32)> = clusters.iter().map(|&c| (c, 0)).collect();
        self.set_fat(&changes)?;
        if let Some(&lowest) = clusters.iter().min() {
            state.next_free = state.next_free.min(lowest);
        }
        Ok(())
    }

    /// Write `data` over clusters, a run of neighbouring ones at a time.
    fn write_clusters(&self, clusters: &[u32], data: &[u8]) -> Result<(), Fat32Error> {
        let size = self.cluster_bytes();
        let mut i = 0;
        while i < clusters.len() {
            let mut j = i + 1;
            while j < clusters.len() && clusters[j] == clusters[j - 1] + 1 {
                j += 1;
            }
            let start = (i * size).min(data.len());
            let end = (j * size).min(data.len());
            if start < end {
                self.volume.write_at(self.cluster_offset(clusters[i])?, &data[start..end])?;
            }
            i = j;
        }
        Ok(())
    }

    /// New clusters holding `data` (none for no data), chained; the
    /// clusters promised to held files among them only if `promised` (a
    /// write-back's, `promised_free_clusters`).
    fn store(&self, state: &mut WriteState, data: &[u8], promised: bool) -> Result<u32, Fat32Error> {
        if data.len() as u64 > u32::MAX as u64 {
            return Err(Fat32Error::TooLarge(data.len() as u64));
        }
        let count = data.len().div_ceil(self.cluster_bytes());
        let clusters = if promised { self.promised_free_clusters(state, count)? } else { self.free_clusters(state, count)? };
        self.write_clusters(&clusters, data)?;
        self.chain(&clusters)?;
        Ok(clusters.first().copied().unwrap_or(0))
    }

    // ── Directory slots ──

    fn slot_offset(&self, chain: &[u32], slot: u32) -> Result<u64, Fat32Error> {
        let per_cluster = (self.cluster_bytes() / DIR_ENTRY_SIZE) as u32;
        let cluster = *chain.get((slot / per_cluster) as usize).ok_or(Fat32Error::BrokenChain(slot))?;
        Ok(self.cluster_offset(cluster)? + (slot % per_cluster) as u64 * DIR_ENTRY_SIZE as u64)
    }

    /// Write consecutive slots from `first` of the directory whose
    /// clusters are `chain`.
    fn write_slots(&self, state: &Writing<'_>, chain: &[u32], first: u32, slots: &[[u8; 32]]) -> Result<(), Fat32Error> {
        state.changing(chain[0]);
        let per_cluster = (self.cluster_bytes() / DIR_ENTRY_SIZE) as u32;
        let mut i = 0usize;
        while i < slots.len() {
            let slot = first + i as u32;
            // As many as are left in this cluster, in one write.
            let n = ((per_cluster - slot % per_cluster) as usize).min(slots.len() - i);
            let bytes: Vec<u8> = slots[i..i + n].iter().flatten().copied().collect();
            self.volume.write_at(self.slot_offset(chain, slot)?, &bytes)?;
            i += n;
        }
        Ok(())
    }

    fn read_slot(&self, chain: &[u32], slot: u32) -> Result<[u8; 32], Fat32Error> {
        let mut raw = [0u8; 32];
        self.volume.read_at(self.slot_offset(chain, slot)?, &mut raw)?;
        Ok(raw)
    }

    /// Mark an entry's slots (its long name's too) deleted, in one write
    /// (each a write to the disk, which the program waits for).
    fn delete_slots(&self, state: &Writing<'_>, directory: u32, place: Place) -> Result<(), Fat32Error> {
        let chain = self.cluster_chain(directory)?;
        let first = place.slot - place.lfn_slots;
        let mut slots = Vec::with_capacity(place.lfn_slots as usize + 1);
        for slot in first..=place.slot {
            let mut raw = self.read_slot(&chain, slot)?;
            raw[0] = 0xE5;
            slots.push(raw);
        }
        self.write_slots(state, &chain, first, &slots)
    }

    /// Add an entry named `name` to a directory (`short`: the short
    /// entry's fields but its name), growing the directory if it is full.
    fn add_entry(&self, state: &mut Writing<'_>, directory: u32, name: &str, short: &[u8; 32]) -> Result<(), Fat32Error> {
        valid_name(name)?;
        state.changing(directory);
        let mut chain = self.cluster_chain(directory)?;
        let per_cluster = self.cluster_bytes() / DIR_ENTRY_SIZE;
        // Every slot's first byte and the short names taken.
        let mut firsts = Vec::with_capacity(chain.len() * per_cluster);
        let mut taken = Vec::new();
        let mut end = None;
        for &cluster in &chain {
            let data = self.read_cluster(cluster)?;
            for raw in data.chunks_exact(DIR_ENTRY_SIZE) {
                if end.is_none() && raw[0] == 0 {
                    end = Some(firsts.len());
                }
                if end.is_none() && raw[0] != 0xE5 && raw[11] != 0x0F {
                    taken.push(<[u8; 11]>::try_from(&raw[..11]).unwrap());
                }
                firsts.push(raw[0]);
            }
        }
        let end = end.unwrap_or(firsts.len());
        let (short_name, needs_long) = match exact_short_name(name) {
            Some(raw) if !taken.contains(&raw) => (raw, false),
            _ => (generated_short_name(name, &taken)?, true),
        };
        let slots = entry_slots(name, short_name, short, needs_long);
        // The first run of free slots long enough: deleted ones before the
        // end, or from the end on.
        let free = |i: usize| i >= end || firsts[i] == 0xE5;
        let mut start = None;
        let mut run = 0;
        for i in 0..firsts.len() {
            if free(i) {
                run += 1;
                if run == slots.len() {
                    start = Some(i + 1 - run);
                    break;
                }
            } else {
                run = 0;
            }
        }
        let start = match start {
            Some(start) => start,
            None => {
                // Grow by zeroed clusters; the run goes on into them.
                let start = firsts.len() - run;
                let needed = (start + slots.len()).div_ceil(per_cluster) - chain.len();
                let new = self.free_clusters(state, needed)?;
                let zero = vec![0u8; self.cluster_bytes()];
                for &cluster in &new {
                    self.volume.write_at(self.cluster_offset(cluster)?, &zero)?;
                }
                self.chain(&new)?;
                self.set_fat(&[(*chain.last().unwrap(), new[0])])?;
                firsts.extend(core::iter::repeat_n(0, new.len() * per_cluster));
                chain.extend(new);
                start
            }
        };
        let after = start + slots.len();
        self.write_slots(state, &chain, start as u32, &slots)?;
        // The entry took the end's place: the slot after it ends the
        // directory now.
        if after > end && after < firsts.len() && firsts[after] != 0 {
            self.volume.write_at(self.slot_offset(&chain, after as u32)?, &[0])?;
        }
        Ok(())
    }

    // ── Room for entries ──

    /// The slots a directory cluster holds.
    pub fn slots_per_cluster(&self) -> u32 {
        (self.cluster_bytes() / DIR_ENTRY_SIZE) as u32
    }

    /// The slots after the last entry of the directory at `path`, in the
    /// clusters it has: entries added there take no more clusters.
    pub fn free_slots_at_end(&self, path: &str) -> Result<u32, Fat32Error> {
        let components = normalize_path(path);
        let cluster = self.directory_cluster(&components, path)?;
        let chain = self.cluster_chain(cluster)?;
        let per_cluster = self.slots_per_cluster();
        for (index, &cluster) in chain.iter().enumerate() {
            let data = self.read_cluster(cluster)?;
            if let Some(slot) = data.chunks_exact(DIR_ENTRY_SIZE).position(|raw| raw[0] == 0) {
                return Ok((chain.len() - index) as u32 * per_cluster - slot as u32);
            }
        }
        Ok(0)
    }

    // ── What programs do ──

    /// Make the file at `path` hold `data` (made, or replaced): a file no
    /// handle holds, which no promise kept room for (Err(Full) when the
    /// clusters it needs are promised to held files, #1848).
    pub fn write_file(&self, path: &str, data: &[u8]) -> Result<(), Fat32Error> {
        self.write_file_as(path, data, false)
    }

    /// `write_file` of a held file's contents written back (the lazy
    /// writer's, a handle let go): what it grew by was promised
    /// (`promise`), so it may take promised clusters (#1848).
    pub fn write_back_file(&self, path: &str, data: &[u8]) -> Result<(), Fat32Error> {
        self.write_file_as(path, data, true)
    }

    fn write_file_as(&self, path: &str, data: &[u8], promised: bool) -> Result<(), Fat32Error> {
        let mut state = self.lock_writer()?;
        let components = normalize_path(path);
        let Some((name, parents)) = components.split_last() else {
            return Err(Fat32Error::IsADirectory(path.to_string()));
        };
        valid_name(name)?;
        let parent = self.directory_cluster(parents, path)?;
        let existing = self.find_in(parent, name)?;
        if existing.as_ref().is_some_and(|f| f.entry.is_directory()) {
            return Err(Fat32Error::IsADirectory(path.to_string()));
        }
        let now = fat_time((self.clock)());
        let first = match self.store(&mut state, data, promised) {
            Ok(first) => first,
            // No room for a second copy: the old file's clusters take the
            // new data (#125).
            Err(Fat32Error::Full) if existing.as_ref().is_some_and(|f| f.entry.cluster >= 2) => {
                self.replace_in_place(&mut state, parent, existing.as_ref().unwrap(), data, now, promised)?;
                return self.volume.flush();
            }
            Err(error) => return Err(error),
        };
        match existing {
            Some(found) => {
                self.point_entry(&state, parent, &found, first, data.len() as u32, now)?;
                self.free_chain(&mut state, found.entry.cluster)?;
            }
            None => {
                let short = new_short_entry(0x20, first, data.len() as u32, now);
                self.add_entry(&mut state, parent, name, &short)?;
            }
        }
        self.volume.flush()
    }

    /// Point a file's short entry at `first`, `size` bytes long, written
    /// `now`.
    fn point_entry(&self, state: &Writing<'_>, parent: u32, found: &Found, first: u32, size: u32, now: (u16, u16)) -> Result<(), Fat32Error> {
        let chain = self.cluster_chain(parent)?;
        let mut short = self.read_slot(&chain, found.place.slot)?;
        set_entry_cluster(&mut short, first);
        short[28..32].copy_from_slice(&size.to_le_bytes());
        short[22..24].copy_from_slice(&now.1.to_le_bytes());
        short[24..26].copy_from_slice(&now.0.to_le_bytes());
        short[18..20].copy_from_slice(&now.0.to_le_bytes());
        short[11] |= 0x20; // archive: changed
        self.write_slots(state, &chain, found.place.slot, &[short])
    }

    /// Replace a file's contents in its own clusters, when the volume has
    /// no room for the new contents beside the old (#125): it then needs
    /// only what it grows by. The volume stays consistent at every step,
    /// as with a copy written beside the old: the clusters it grows by are
    /// filled and chained before the file's chain reaches them, its size
    /// is set before a shorter chain is cut, and what it gives back is
    /// freed last. Its contents are the one thing not kept whole: cut off
    /// part-way (the power, a disk error), the file holds part old, part
    /// new data, which a copy beside the old would not; there was no room
    /// for that copy.
    /// (Promised clusters taken only if `promised`, as by `store`.)
    fn replace_in_place(&self, state: &mut Writing<'_>, parent: u32, found: &Found, data: &[u8], now: (u16, u16), promised: bool) -> Result<(), Fat32Error> {
        self.forget_chain(found.entry.cluster);
        let old = self.cluster_chain(found.entry.cluster)?;
        let needed = data.len().div_ceil(self.cluster_bytes());
        let kept = needed.min(old.len());
        // Growing: the clusters added (none if there is no room for them),
        // filled and chained among themselves first.
        let added = if promised { self.promised_free_clusters(state, needed - kept)? } else { self.free_clusters(state, needed - kept)? };
        let split = kept * self.cluster_bytes();
        if !added.is_empty() {
            self.write_clusters(&added, &data[split..])?;
            self.chain(&added)?;
        }
        if kept > 0 {
            self.write_clusters(&old[..kept], &data[..split.min(data.len())])?;
        }
        if let Some(&first_added) = added.first() {
            self.set_fat(&[(old[kept - 1], first_added)])?;
        }
        let first = if needed == 0 { 0 } else { old[0] };
        self.point_entry(state, parent, found, first, data.len() as u32, now)?;
        // Shrinking: the rest of the old chain cut off and given back.
        if kept < old.len() {
            if kept > 0 {
                self.set_fat(&[(old[kept - 1], END_OF_CHAIN)])?;
            }
            let freed: Vec<(u32, u32)> = old[kept..].iter().map(|&c| (c, 0)).collect();
            self.set_fat(&freed)?;
            if let Some(&lowest) = old[kept..].iter().min() {
                state.next_free = state.next_free.min(lowest);
            }
        }
        Ok(())
    }

    /// Set the times of the file or directory at `path` (FILETIMEs: 100
    /// ns since 1601; None leaves one as it is) in its directory entry, as
    /// FAT keeps them (`fat_write_time`, `fat_creation_time`,
    /// `fat_access_date`). The root has no entry, and no times to set. A
    /// time FAT does not keep (`fat_keeps`: before 1980, after 2107) is
    /// refused, and none is set.
    pub fn set_times(&self, path: &str, created: Option<u64>, accessed: Option<u64>, written: Option<u64>) -> Result<(), Fat32Error> {
        let state = self.lock_writer()?;
        if normalize_path(path).is_empty() {
            return Ok(());
        }
        // (All of them, before any is written.)
        for (at, round_up) in [(created, false), (accessed, false), (written, true)] {
            at.map_or(Ok(()), |at| fat_keeps(at, round_up))?;
        }
        let found = self.find(path)?;
        let chain = self.cluster_chain(found.parent)?;
        let mut short = self.read_slot(&chain, found.place.slot)?;
        if let Some(at) = created {
            let (date, time, tenths) = fat_creation_time(at);
            short[13] = tenths;
            short[14..16].copy_from_slice(&time.to_le_bytes());
            short[16..18].copy_from_slice(&date.to_le_bytes());
        }
        if let Some(at) = accessed {
            short[18..20].copy_from_slice(&fat_access_date(at).to_le_bytes());
        }
        if let Some(at) = written {
            let (date, time) = fat_write_time(at);
            short[22..24].copy_from_slice(&time.to_le_bytes());
            short[24..26].copy_from_slice(&date.to_le_bytes());
        }
        self.write_slots(&state, &chain, found.place.slot, &[short])?;
        self.volume.flush()
    }

    /// Set the read-only, hidden, system and archive bits of the entry
    /// at `path` (`KEPT_ATTRIBUTES` of `attributes`; what says it is a
    /// directory stays), as SetFileAttributes does. The root has no
    /// entry, and nothing to set.
    pub fn set_attributes(&self, path: &str, attributes: u8) -> Result<(), Fat32Error> {
        use crate::fat32::KEPT_ATTRIBUTES;
        let state = self.lock_writer()?;
        if normalize_path(path).is_empty() {
            return Ok(());
        }
        let found = self.find(path)?;
        let chain = self.cluster_chain(found.parent)?;
        let mut short = self.read_slot(&chain, found.place.slot)?;
        short[11] = (short[11] & !KEPT_ATTRIBUTES) | (attributes & KEPT_ATTRIBUTES);
        self.write_slots(&state, &chain, found.place.slot, &[short])?;
        self.volume.flush()
    }

    /// Make a directory at `path` (its parent must be there).
    pub fn create_dir(&self, path: &str) -> Result<(), Fat32Error> {
        let mut state = self.lock_writer()?;
        let components = normalize_path(path);
        let Some((name, parents)) = components.split_last() else {
            return Err(Fat32Error::AlreadyExists(path.to_string()));
        };
        valid_name(name)?;
        let parent = self.directory_cluster(parents, path)?;
        if self.find_in(parent, name)?.is_some() {
            return Err(Fat32Error::AlreadyExists(path.to_string()));
        }
        let now = fat_time((self.clock)());
        let cluster = self.free_clusters(&mut state, 1)?[0];
        state.changing(cluster);
        let mut data = vec![0u8; self.cluster_bytes()];
        let mut dot = new_short_entry(0x10, cluster, 0, now);
        dot[..11].copy_from_slice(b".          ");
        // ".." of a directory in the root says cluster 0.
        let mut dotdot = new_short_entry(0x10, if parent == self.root_cluster { 0 } else { parent }, 0, now);
        dotdot[..11].copy_from_slice(b"..         ");
        data[..32].copy_from_slice(&dot);
        data[32..64].copy_from_slice(&dotdot);
        self.volume.write_at(self.cluster_offset(cluster)?, &data)?;
        self.chain(&[cluster])?;
        let short = new_short_entry(0x10, cluster, 0, now);
        self.add_entry(&mut state, parent, name, &short)?;
        self.volume.flush()
    }

    /// Remove the file or empty directory at `path`.
    pub fn remove(&self, path: &str) -> Result<(), Fat32Error> {
        let mut state = self.lock_writer()?;
        let found = self.find(path)?;
        if found.entry.is_directory() && found.entry.cluster >= 2 {
            let inside = self.read_directory(found.entry.cluster)?;
            if inside.iter().any(|e| e.name != "." && e.name != "..") {
                return Err(Fat32Error::DirectoryNotEmpty(path.to_string()));
            }
        }
        self.delete_slots(&state, found.parent, found.place)?;
        self.free_chain(&mut state, found.entry.cluster)?;
        self.volume.flush()
    }

    /// Move or rename `from` to `to`, replacing a file there.
    pub fn rename(&self, from: &str, to: &str) -> Result<(), Fat32Error> {
        let mut state = self.lock_writer()?;
        let source = self.find(from)?;
        let to_components = normalize_path(to);
        let Some((name, parents)) = to_components.split_last() else {
            return Err(Fat32Error::AlreadyExists(to.to_string()));
        };
        valid_name(name)?;
        let from_components = normalize_path(from);
        let inside_itself = source.entry.is_directory()
            && to_components.len() > from_components.len()
            && from_components.iter().zip(&to_components).all(|(a, b)| crate::filesystem::same_name(a, b));
        if inside_itself {
            return Err(Fat32Error::InvalidName(to.to_string()));
        }
        let parent = self.directory_cluster(parents, to)?;
        if let Some(target) = self.find_in(parent, name)? {
            let same = target.parent == source.parent && target.place == source.place;
            if !same {
                if target.entry.is_directory() || source.entry.is_directory() {
                    return Err(Fat32Error::AlreadyExists(to.to_string()));
                }
                self.delete_slots(&state, target.parent, target.place)?;
                self.free_chain(&mut state, target.entry.cluster)?;
            }
        }
        let source_chain = self.cluster_chain(source.parent)?;
        let short = self.read_slot(&source_chain, source.place.slot)?;
        self.add_entry(&mut state, parent, name, &short)?;
        // The old entry's slots may have moved in the directory if it grew;
        // they stay where they were (directories only grow at the end).
        self.delete_slots(&state, source.parent, source.place)?;
        if source.entry.is_directory() && parent != source.parent && source.entry.cluster >= 2 {
            let chain = self.cluster_chain(source.entry.cluster)?;
            let mut dotdot = self.read_slot(&chain, 1)?;
            if &dotdot[..2] == b".." {
                set_entry_cluster(&mut dotdot, if parent == self.root_cluster { 0 } else { parent });
                self.write_slots(&state, &chain, 1, &[dotdot])?;
            }
        }
        self.volume.flush()
    }

    // ── Links: one file's clusters under a second name (#1782) ──

    /// The first cluster of the file at `path` (0: it is empty). Two
    /// entries with the same first cluster hold the same data ([`Self::link`]).
    pub fn first_cluster(&self, path: &str) -> Result<u32, Fat32Error> {
        let found = self.find(path)?;
        if found.entry.is_directory() {
            return Err(Fat32Error::IsADirectory(path.to_string()));
        }
        Ok(found.entry.cluster)
    }

    /// Make the file at `to` hold what the file at `from` holds, without
    /// copying it: `to`'s entry is made, or pointed at `from`'s clusters,
    /// in one directory write; `from` keeps them too. What `to` held is
    /// given back when `free_old`; else the caller knows another entry
    /// holds it. Until one of the two names goes with [`Self::forget`],
    /// two entries share clusters (which `check` reports), so removing
    /// either with [`Self::remove`] would give back the other's data.
    /// Taking no free space, this is how the kernel's update puts a new
    /// kernel in `EFI\BOOT` on a partition with no room for a copy.
    pub fn link(&self, from: &str, to: &str, free_old: bool) -> Result<(), Fat32Error> {
        let mut state = self.lock_writer()?;
        self.forget_chains();
        let source = self.find(from)?;
        if source.entry.is_directory() {
            return Err(Fat32Error::IsADirectory(from.to_string()));
        }
        let components = normalize_path(to);
        let Some((name, parents)) = components.split_last() else {
            return Err(Fat32Error::InvalidName(to.to_string()));
        };
        valid_name(name)?;
        let parent = self.directory_cluster(parents, to)?;
        let now = fat_time((self.clock)());
        let (first, size) = (source.entry.cluster, source.entry.size);
        match self.find_in(parent, name)? {
            Some(target) if target.entry.is_directory() => return Err(Fat32Error::IsADirectory(to.to_string())),
            // Already the same data (a step done before a cut).
            Some(target) if target.entry.cluster == first && target.entry.size == size => {}
            Some(target) => {
                self.point_entry(&state, parent, &target, first, size, now)?;
                if free_old && target.entry.cluster != first {
                    self.free_chain(&mut state, target.entry.cluster)?;
                }
            }
            None => {
                let mut short = new_short_entry(0x20, first, size, now);
                // The times of the data, not of the name.
                let source_chain = self.cluster_chain(source.parent)?;
                let old = self.read_slot(&source_chain, source.place.slot)?;
                short[13..20].copy_from_slice(&old[13..20]);
                short[22..26].copy_from_slice(&old[22..26]);
                self.add_entry(&mut state, parent, name, &short)?;
            }
        }
        self.volume.flush()
    }

    /// Remove the entry of the file at `path` and keep its clusters:
    /// another entry holds them ([`Self::link`]).
    pub fn forget(&self, path: &str) -> Result<(), Fat32Error> {
        let state = self.lock_writer()?;
        self.forget_chains();
        let found = self.find(path)?;
        if found.entry.is_directory() {
            return Err(Fat32Error::IsADirectory(path.to_string()));
        }
        self.delete_slots(&state, found.parent, found.place)?;
        self.volume.flush()
    }

    /// Give back the clusters marked used that no file or directory
    /// reaches (what a write cut off part-way leaves: a kernel staged on
    /// the ESP when the power went is a kernel's worth, #1782): how many.
    /// Only while nothing else writes the volume.
    pub fn free_lost_clusters(&self) -> Result<u32, Fat32Error> {
        let mut state = self.lock_writer()?;
        self.forget_chains();
        let fat = self.fat_entries()?;
        let end = self.cluster_count + 2;
        let mut reached = vec![false; end as usize];
        // A chain's clusters, to the first one reached already or `limit`
        // of them: whether `first` was new, and the last one marked if the
        // chain goes on past the limit (a file's chain longer than its
        // size needs, a file growing in place cut off, #1806).
        let mark = |reached: &mut Vec<bool>, first: u32, limit: u32| -> (bool, Option<u32>) {
            let new = (2..end).contains(&first) && !reached[first as usize];
            let (mut cluster, mut last, mut count) = (first, None, 0u32);
            while (2..end).contains(&cluster) && !reached[cluster as usize] {
                if count == limit {
                    return (new, last);
                }
                reached[cluster as usize] = true;
                (last, count) = (Some(cluster), count + 1);
                cluster = fat[cluster as usize];
            }
            (new, None)
        };
        mark(&mut reached, self.root_cluster, u32::MAX);
        let cluster_bytes = self.cluster_bytes() as u64;
        let mut cuts = Vec::new();
        let mut stack = vec![self.root_cluster];
        while let Some(directory) = stack.pop() {
            for (entry, _) in self.read_directory_from_volume(directory)? {
                if entry.name == "." || entry.name == ".." || entry.cluster < 2 {
                    continue;
                }
                let limit = if entry.is_directory() { u32::MAX } else { (entry.size as u64).div_ceil(cluster_bytes).max(1) as u32 };
                // A directory once (a link of a file is reached twice).
                let (new, cut) = mark(&mut reached, entry.cluster, limit);
                if new && entry.is_directory() {
                    stack.push(entry.cluster);
                }
                cuts.extend(cut);
            }
        }
        // Chains longer than their files end where the files do, then
        // what is past the ends is given back with the rest.
        if !cuts.is_empty() {
            let ends: Vec<(u32, u32)> = cuts.iter().map(|&c| (c, END_OF_CHAIN)).collect();
            self.set_fat(&ends)?;
        }
        // Bad clusters (0x0FFFFFF7) stay marked.
        let lost: Vec<(u32, u32)> = (2..end).filter(|&c| fat[c as usize] != 0 && fat[c as usize] != 0x0FFF_FFF7 && !reached[c as usize]).map(|c| (c, 0)).collect();
        if let Some(&(lowest, _)) = lost.first() {
            self.set_fat(&lost)?;
            state.next_free = state.next_free.min(lowest);
        }
        self.volume.flush()?;
        Ok(lost.len() as u32)
    }

    /// The bytes a file of `len` bytes takes on the volume (whole
    /// clusters).
    pub fn allocated(&self, len: u64) -> u64 {
        let cluster = self.cluster_bytes() as u64;
        len.div_ceil(cluster) * cluster
    }

    // ── Files changed in place (#1806) ──

    /// Write `bytes` at `offset` of a file whose clusters are `clusters`
    /// (within them), a run of neighbouring clusters at a time.
    fn write_range(&self, clusters: &[u32], offset: u64, bytes: &[u8]) -> Result<(), Fat32Error> {
        let cluster_bytes = self.cluster_bytes() as u64;
        let mut done = 0;
        while done < bytes.len() {
            let at = offset + done as u64;
            let index = (at / cluster_bytes) as usize;
            let first = *clusters.get(index).ok_or(Fat32Error::BrokenChain(index as u32))?;
            let mut run = 1;
            while clusters.get(index + run).is_some_and(|&next| next == first + run as u32) {
                run += 1;
            }
            let within = at % cluster_bytes;
            let take = ((run as u64 * cluster_bytes - within) as usize).min(bytes.len() - done);
            self.volume.write_at(self.cluster_offset(first)? + within, &bytes[done..done + take])?;
            done += take;
        }
        Ok(())
    }

    /// Change the file at `path` where it is (#1806): made `size` bytes
    /// long (cut, or grown by the clusters it needs, zeros where `parts`
    /// put nothing), `parts` (offset, bytes, within `size`) written over
    /// its clusters, its entry's size and write time set once. Nothing
    /// else of it is written: a file rewritten whole each time it was
    /// changed (`write_file`) took a new chain, its directory entry
    /// pointed at it and the old one given back, for 1 KiB changed in a
    /// 66 MB download.
    ///
    /// The volume stays consistent at every write: what the file grows by
    /// is filled and chained before its chain reaches it, the chain
    /// reaches it before the entry says the file is longer (cut off in
    /// between, the chain is longer than the file needs: `check` counts
    /// the rest lost, `free_lost_clusters` gives it back), the entry says
    /// the file is shorter before its chain is cut, and what is cut off is
    /// given back last. The data is not kept whole as `write_file` keeps
    /// it: cut off part-way, each sector written holds the old bytes or
    /// the new.
    pub fn write_parts(&self, path: &str, size: u64, parts: &[(u64, &[u8])]) -> Result<(), Fat32Error> {
        if size > u32::MAX as u64 {
            return Err(Fat32Error::TooLarge(size));
        }
        let mut state = self.lock_writer()?;
        let found = self.find(path)?;
        if found.entry.is_directory() {
            return Err(Fat32Error::IsADirectory(path.to_string()));
        }
        let cluster_bytes = self.cluster_bytes() as u64;
        let first = found.entry.cluster;
        self.forget_chain(first);
        let chain = if first >= 2 { self.cluster_chain(first)? } else { Vec::new() };
        let needed = size.div_ceil(cluster_bytes) as usize;
        // (A chain longer than its file, left by a cut: the file's still.)
        let kept = needed.min(chain.len());
        // (A held file's write-back: what it grew by was promised, #1848.)
        let added = self.promised_free_clusters(&mut state, needed - kept)?;
        let mut clusters = chain[..kept].to_vec();
        clusters.extend_from_slice(&added);
        // Zeros where the file grows and no part goes (the old last
        // cluster's bytes past its end, and new clusters, hold anything).
        let mut spans: Vec<(u64, u64)> = parts.iter().map(|&(at, bytes)| (at, (at + bytes.len() as u64).min(size))).filter(|&(at, end)| at < end).collect();
        spans.sort_unstable();
        let mut at = (found.entry.size as u64).min(size);
        let zeros = vec![0u8; (cluster_bytes as usize).max(64 * 1024)];
        let fill = |from: u64, to: u64| -> Result<(), Fat32Error> {
            let mut from = from;
            while from < to {
                let n = ((to - from) as usize).min(zeros.len());
                self.write_range(&clusters, from, &zeros[..n])?;
                from += n as u64;
            }
            Ok(())
        };
        for &(start, end) in &spans {
            if start > at {
                fill(at, start)?;
            }
            at = at.max(end);
        }
        fill(at, size)?;
        for &(offset, bytes) in parts {
            if offset < size {
                let n = ((size - offset) as usize).min(bytes.len());
                self.write_range(&clusters, offset, &bytes[..n])?;
            }
        }
        // Grown: the new clusters chained, then the old chain to them.
        if let Some(&first_added) = added.first() {
            self.chain(&added)?;
            if kept > 0 {
                self.set_fat(&[(chain[kept - 1], first_added)])?;
            }
        }
        let now = fat_time((self.clock)());
        self.point_entry(&state, found.parent, &found, clusters.first().copied().unwrap_or(0), size as u32, now)?;
        // Cut: the rest of the chain cut off and given back.
        if kept < chain.len() {
            if kept > 0 {
                self.set_fat(&[(chain[kept - 1], END_OF_CHAIN)])?;
            }
            let freed: Vec<(u32, u32)> = chain[kept..].iter().map(|&c| (c, 0)).collect();
            self.set_fat(&freed)?;
            if let Some(&lowest) = chain[kept..].iter().min() {
                state.next_free = state.next_free.min(lowest);
            }
        }
        self.forget_chain(first);
        self.volume.flush()
    }
}

/// FAT[1]'s bit that says the volume was put away properly (Microsoft's
/// ClnShutBitMask): clear while it is in use, set when it is shut down.
const CLEAN_SHUTDOWN: u32 = 0x0800_0000;

impl Fat32FileSystem {
    /// What was written to the volume is on its medium when this returns
    /// (`Volume::sync`: a disk's write cache written out): a program's
    /// FlushFileBuffers (#1833). The file system itself keeps nothing
    /// back: its writes reach the volume as they are made.
    pub fn sync(&self) -> Result<(), Fat32Error> {
        self.volume.sync()
    }

    /// Put the free clusters' count and the next free one into FSInfo and
    /// its backup (unknown since the first write), for a volume that was
    /// filled and is let go of. The next write marks them unknown again.
    pub fn record_free_clusters(&self) -> Result<(), Fat32Error> {
        let mut state = self.lock_writer()?;
        let entries = self.fat_entries()?;
        let free = entries[2..].iter().filter(|&&entry| entry == 0).count() as u32;
        let next = entries[2..].iter().position(|&entry| entry == 0).map_or(u32::MAX, |at| at as u32 + 2);
        let mut words = [0u8; 8];
        words[..4].copy_from_slice(&free.to_le_bytes());
        words[4..].copy_from_slice(&next.to_le_bytes());
        let sector = self.bytes_per_sector as u64;
        let mut boot = vec![0u8; 512];
        self.volume.read_at(0, &mut boot)?;
        let backup = u16::from_le_bytes([boot[50], boot[51]]) as u32;
        let backup_info = if backup == 0 { 0 } else { backup + self.fsinfo_sector };
        for info in [self.fsinfo_sector, backup_info] {
            if self.fsinfo_sector == 0 || info == 0 || info >= self.reserved_sectors {
                continue;
            }
            let at = info as u64 * sector;
            let mut there = vec![0u8; 512];
            self.volume.read_at(at, &mut there)?;
            if there[0..4] == 0x41615252u32.to_le_bytes() {
                self.volume.write_at(at + 488, &words)?;
            }
        }
        state.fsinfo_cleared = false;
        Ok(())
    }

    /// Whether the volume was shut down cleanly (FAT[1]'s bit).
    pub fn cleanly_shut_down(&self) -> Result<bool, Fat32Error> {
        let mut entry = [0u8; 4];
        self.volume.read_at(self.reserved_sectors as u64 * self.bytes_per_sector as u64 + 4, &mut entry)?;
        Ok(u32::from_le_bytes(entry) & CLEAN_SHUTDOWN != 0)
    }

    /// Mark the volume in use (`clean` false, when it is mounted to be
    /// written) or shut down cleanly (as the system goes off): FAT[1] in
    /// every copy of the FAT, then flushed to the disk. The clean mark is
    /// only written once all that was written is on the medium, and never
    /// after some of it was lost (#2872): the next start checks the volume
    /// then.
    pub fn mark_clean(&self, clean: bool) -> Result<(), Fat32Error> {
        if !self.volume.writable() {
            return Err(Fat32Error::ReadOnly);
        }
        let _one_writer = self.writer.lock().unwrap();
        if clean {
            if self.volume.lost_writes() {
                return Err(Fat32Error::Io("some of what was written to it did not reach the disk"));
            }
            self.volume.sync()?;
        }
        let sector = self.bytes_per_sector as u64;
        for fat in 0..self.fat_count as u64 {
            let at = (self.reserved_sectors as u64 + fat * self.fat_sectors as u64) * sector + 4;
            let mut entry = [0u8; 4];
            self.volume.read_at(at, &mut entry)?;
            let old = u32::from_le_bytes(entry);
            let new = if clean { old | CLEAN_SHUTDOWN } else { old & !CLEAN_SHUTDOWN };
            if new != old {
                self.volume.write_at(at, &new.to_le_bytes())?;
            }
        }
        if clean {
            self.volume.sync()
        } else {
            self.volume.flush()
        }
    }
}

#[cfg(test)]
mod lost_tests;
#[cfg(test)]
mod room_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::super::tests::test_image;
    use super::*;
    use alloc::sync::Arc;

    fn writable(image: Vec<u8>) -> (Arc<MemoryVolume>, Fat32FileSystem) {
        let volume = Arc::new(MemoryVolume::new(image));
        let fs = Fat32FileSystem::from_volume(volume.clone()).unwrap();
        (volume, fs)
    }

    fn names(fs: &Fat32FileSystem, path: &str) -> Vec<String> {
        fs.list(path).unwrap().into_iter().map(|e| e.name).filter(|n| n != "." && n != "..").collect()
    }

    #[test]
    fn clean_shutdown_bit_in_every_fat() {
        let mut image = test_image();
        for fat in 0..2 {
            let at = (4 + fat * 4) * 512 + 4;
            image[at..at + 4].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes());
        }
        let (volume, fs) = writable(image);
        assert!(fs.cleanly_shut_down().unwrap());
        fs.mark_clean(false).unwrap();
        assert!(!fs.cleanly_shut_down().unwrap());
        for fat in 0..2u64 {
            let mut entry = [0u8; 4];
            volume.read_at((4 + fat * 4) * 512 + 4, &mut entry).unwrap();
            assert_eq!(u32::from_le_bytes(entry), 0x07FF_FFFF);
        }
        fs.mark_clean(true).unwrap();
        assert!(fs.cleanly_shut_down().unwrap());
        // A read-only volume is left as it is.
        let read_only = Fat32FileSystem::from_volume(Arc::new(test_image())).unwrap();
        assert_eq!(read_only.mark_clean(true), Err(Fat32Error::ReadOnly));
    }

    #[test]
    fn a_file_s_extents_hold_its_bytes_in_order() {
        let (volume, fs) = writable(test_image());
        let data: Vec<u8> = (0..1500u32).map(|i| i as u8).collect();
        fs.write_file("/CRASH.BIN", &data).unwrap();
        let extents = fs.file_extents("/CRASH.BIN").unwrap();
        assert_eq!(extents.iter().map(|&(_, length)| length).sum::<u64>(), 1536, "three whole clusters");
        let mut read = Vec::new();
        for &(offset, length) in &extents {
            let mut piece = vec![0u8; length as usize];
            volume.read_at(offset, &mut piece).unwrap();
            read.extend_from_slice(&piece);
        }
        assert_eq!(&read[..1500], &data[..]);
        fs.write_file("/EMPTY.BIN", b"").unwrap();
        assert_eq!(fs.file_extents("/EMPTY.BIN").unwrap(), Vec::new());
        assert!(matches!(fs.file_extents("/Documents"), Err(Fat32Error::IsADirectory(_))));
        assert!(fs.file_extents("/MISSING.BIN").is_err());
    }

    #[test]
    fn fat_times_round_trip() {
        // 2026-11-27 13:45:58 UTC.
        let unix = 1_795_787_158;
        let (date, time) = fat_time(unix);
        assert_eq!(date >> 9, 46);
        assert_eq!((date >> 5) & 0xF, 11);
        assert_eq!(date & 0x1F, 27);
        assert_eq!(unix_time(date, time), unix);
        assert_eq!(fat_time(0), (0x21, 0));
        assert_eq!(unix_time(0x21, 0), 315_532_800);
    }

    #[test]
    fn times_are_kept_as_windows_fat_driver_keeps_them() {
        let ms = filetime::from_unix_ms;
        // 2026-11-27 13:45:57.123 UTC.
        let at = ms(1_795_787_157_123);
        // The write time rounded up to its 2 seconds: 13:45:58.
        assert_eq!(fat_write_time(at), fat_time(1_795_787_158));
        assert_eq!(fat_write_time(ms(1_795_787_158_000)), fat_time(1_795_787_158), "an even second stays");
        assert_eq!(fat_write_time(ms(1_795_787_158_001)), fat_time(1_795_787_160));
        assert_eq!(fat_write_time(ms(1_795_787_158_000) + 1), fat_time(1_795_787_160), "100 ns past it: the next (#778)");
        // The creation time down to 10 ms: 13:45:56 and 112 units of 10 ms.
        let (date, time, tenths) = fat_creation_time(at);
        assert_eq!((date, time), fat_time(1_795_787_156));
        assert_eq!(tenths, 112);
        assert_eq!(fat_creation_time(ms(1_795_787_156_999)).2, 99);
        assert_eq!(fat_creation_time(ms(1_795_787_157_130) - 1).2, 112, "100 ns short of 113: 112 (#778)");
        // The access time: its day.
        assert_eq!(fat_access_date(at), fat_time(1_795_787_157).0);
        assert_eq!(unix_time(fat_access_date(at), 0), 1_795_737_600);
        // Before FAT's 1980 (and before 1970): 1980-01-01, no part-second.
        assert_eq!(fat_creation_time(ms(5_000)), (0x21, 0, 0));
        assert_eq!(fat_creation_time(12_345), (0x21, 0, 0));
        assert_eq!(fat_write_time(12_345), (0x21, 0));
        // Read back from an entry.
        let mut raw = [0u8; 32];
        raw[13] = tenths;
        raw[14..16].copy_from_slice(&time.to_le_bytes());
        raw[16..18].copy_from_slice(&date.to_le_bytes());
        raw[18..20].copy_from_slice(&fat_access_date(at).to_le_bytes());
        assert_eq!(entry_times(&raw), (1_795_787_157_120, 1_795_737_600));
        assert_eq!(entry_times(&[0u8; 32]), (0, 0), "no times said");
    }

    #[test]
    fn set_times_writes_a_files_and_a_directorys_entry() {
        let (volume, mut fs) = writable(test_image());
        fs.set_clock(|| 1_795_787_158);
        fs.write_file("/Documents/Extracted file.txt", b"7-Zip wrote this").unwrap();
        // 2001-02-03 04:05:07.8901234, 2002-03-04 (any hour),
        // 2003-04-05 06:07:08.5 (FILETIMEs).
        let created = filetime::from_unix_ms(981_173_107_890) + 1234;
        let accessed = filetime::from_unix_ms(1_015_250_000_000);
        let written = filetime::from_unix_ms(1_049_522_828_500);
        fs.set_times("/Documents/extracted FILE.txt", Some(created), Some(accessed), Some(written)).unwrap();
        let entry = fs.entry("/Documents/Extracted file.txt").unwrap();
        assert_eq!(entry.created_ms, 981_173_107_890);
        assert_eq!(entry.accessed, 1_015_200_000);
        assert_eq!(entry.modified, 1_049_522_830, "rounded up to its 2 seconds");
        // As FILETIMEs (#778), what the kernel gives programs.
        assert_eq!(
            entry.file_times(),
            (filetime::from_unix_ms(981_173_107_890), filetime::from_unix_seconds(1_015_200_000), filetime::from_unix_seconds(1_049_522_830))
        );
        let unsaid = crate::fat32::Fat32Entry { created_ms: 0, accessed: 0, modified: 0, ..entry.clone() };
        assert_eq!(unsaid.file_times(), (0, 0, 0), "a time not said stays 0, not 1970");
        assert_eq!(entry.size, 16, "the rest of the entry as it was");
        assert_eq!(fs.read_file("/Documents/Extracted file.txt").unwrap(), b"7-Zip wrote this");
        // None leaves a time; the volume holds it when mounted again.
        fs.set_times("/Documents/Extracted file.txt", None, None, Some(filetime::from_unix_seconds(1_100_000_000))).unwrap();
        let again = Fat32FileSystem::new(volume.image()).unwrap();
        let listed = again.list("/Documents").unwrap().into_iter().find(|e| e.name == "Extracted file.txt").unwrap();
        assert_eq!((listed.created_ms, listed.accessed, listed.modified), (981_173_107_890, 1_015_200_000, 1_100_000_000));
        // A directory's entry; the root has none (nothing to set).
        fs.create_dir("/Documents/Folder").unwrap();
        fs.set_times("/Documents/Folder", Some(created), None, Some(written)).unwrap();
        let folder = fs.entry("/Documents/Folder").unwrap();
        assert_eq!((folder.created_ms, folder.modified), (981_173_107_890, 1_049_522_830));
        assert_eq!(fs.set_times("/", Some(created), None, None), Ok(()));
        assert!(matches!(fs.set_times("/Documents/None.txt", None, None, Some(written)), Err(Fat32Error::NotFound(_))));
        let read_only = Fat32FileSystem::new(test_image()).unwrap();
        assert_eq!(read_only.set_times("/HELLO.TXT", None, None, Some(written)), Err(Fat32Error::ReadOnly));
    }

    /// Times FAT does not keep (#784), as Windows' FAT driver
    /// (FatSetBasicInfo): before 1980 or after 2107 refused, nothing of
    /// the entry set; 1979-12-31 set as 1980-01-01 00:00.
    #[test]
    fn set_times_refuses_a_time_before_1980_as_windows_does() {
        let (_volume, mut fs) = writable(test_image());
        fs.set_clock(|| 1_795_787_158);
        fs.write_file("/OLD.TXT", b"old").unwrap();
        let kept = fs.entry("/OLD.TXT").unwrap();
        // 1965-06-15 12:00:00.1234567 and 1601-01-01 00:00:00.0000001.
        let y1965 = 0x0198_990b_3a63_7687;
        for times in [(Some(y1965), None, None), (None, Some(y1965), None), (None, None, Some(1)), (None, None, Some(DEC_31_1979 - 1))] {
            let (created, accessed, written) = times;
            assert_eq!(fs.set_times("/OLD.TXT", created, accessed, written), Err(Fat32Error::TimeOutOfRange(created.or(accessed).or(written).unwrap())));
        }
        // One refused: the others given with it are not set either.
        assert!(fs.set_times("/OLD.TXT", Some(filetime::from_unix_seconds(1_000_000_000)), None, Some(y1965)).is_err());
        assert_eq!(fs.entry("/OLD.TXT").unwrap(), kept, "nothing set");
        // After 2107: refused; the write time's last second rounds up
        // into 2108, so it is too.
        assert!(fs.set_times("/OLD.TXT", None, None, Some(JAN_1_2108)).is_err());
        assert!(fs.set_times("/OLD.TXT", None, None, Some(JAN_1_2108 - 1)).is_err());
        assert_eq!(fs.set_times("/OLD.TXT", Some(JAN_1_2108 - 1), None, Some(JAN_1_2108 - 2 * filetime::PER_SECOND)), Ok(()));
        // 1979-12-31 (12:00): 1980-01-01 00:00, each time.
        let dec_31 = DEC_31_1979 + 12 * 3600 * filetime::PER_SECOND;
        fs.set_times("/OLD.TXT", Some(dec_31), Some(DEC_31_1979), Some(dec_31)).unwrap();
        let entry = fs.entry("/OLD.TXT").unwrap();
        assert_eq!((entry.created_ms, entry.accessed, entry.modified), (315_532_800_000, 315_532_800, 315_532_800));
        // The error as programs get it: ERROR_INVALID_PARAMETER's kind.
        let error = crate::filesystem::FsError::from(Fat32Error::TimeOutOfRange(y1965));
        assert_eq!(error.kind, crate::filesystem::FsErrorKind::InvalidParameter);
        assert!(error.expected(), "not logged as a fault of the volume");
    }

    /// SetFileAttributes on FAT (#773): read-only, hidden, system and
    /// archive in the entry's attribute byte; a directory stays one; kept
    /// when the file is replaced, renamed or the volume mounted again.
    #[test]
    fn attributes_are_set_in_the_entry() {
        let (volume, fs) = writable(test_image());
        fs.write_file("/Documents/Read only.txt", b"r").unwrap();
        assert_eq!(fs.entry("/Documents/Read only.txt").unwrap().attributes, 0x20, "archive: new");
        fs.set_attributes("/Documents/Read only.txt", 0x01 | 0x02 | 0x10 | 0x08).unwrap();
        assert_eq!(fs.entry("/Documents/READON~1.TXT").unwrap().attributes, 0x03, "not a directory or a label because it was asked");
        fs.create_dir("/Documents/Folder").unwrap();
        fs.set_attributes("/Documents/Folder", 0x04).unwrap();
        assert_eq!(fs.entry("/Documents/Folder").unwrap().attributes, 0x14);
        // Written again: changed (archive), read-only as it was.
        fs.write_file("/Documents/Read only.txt", b"again").unwrap();
        assert_eq!(fs.entry("/Documents/Read only.txt").unwrap().attributes, 0x23);
        fs.rename("/Documents/Read only.txt", "/Documents/Folder/Moved.txt").unwrap();
        let again = Fat32FileSystem::new(volume.image()).unwrap();
        assert_eq!(again.entry("/Documents/Folder/Moved.txt").unwrap().attributes, 0x23);
        assert_eq!(fs.set_attributes("/", 0x01), Ok(()), "the root has no entry");
        assert!(matches!(fs.set_attributes("/Documents/None.txt", 0), Err(Fat32Error::NotFound(_))));
        let read_only = Fat32FileSystem::new(test_image()).unwrap();
        assert_eq!(read_only.set_attributes("/HELLO.TXT", 1), Err(Fat32Error::ReadOnly));
    }

    #[test]
    fn short_names() {
        assert_eq!(&exact_short_name("README.TXT").unwrap(), b"README  TXT");
        assert!(exact_short_name("readme.txt").is_none());
        assert!(exact_short_name("LONGERNAME.TXT").is_none());
        assert!(exact_short_name("A.B.C").is_none());
        let taken = [*b"FIREFO~1EXE"];
        assert_eq!(&generated_short_name("Firefox Setup 140.exe", &taken).unwrap(), b"FIREFO~2EXE");
        assert_eq!(&generated_short_name(".hidden", &[]).unwrap(), b"HIDDEN~1   ");
        // Diacritics their base letters, as the host's 8.3 names have them
        // (`filesystem::short_names`, #772).
        assert_eq!(&generated_short_name("żółw.txt", &[]).unwrap(), b"ZOLW~1  TXT");
        assert_eq!(&generated_short_name("Zażółć gęślą.txt", &[]).unwrap(), b"ZAZOLC~1TXT");
        // An 8.3 name in other case is its own short name, in capitals,
        // unless that is taken.
        assert_eq!(&generated_short_name("ReadMe.txt", &[]).unwrap(), b"README  TXT");
        assert_eq!(&generated_short_name("readme.txt", &[*b"README  TXT"]).unwrap(), b"README~1TXT");
        // Past ~9 the name gives up a character for the number.
        let taken: Vec<[u8; 11]> = (1..=9).map(|n| { let mut raw = *b"LONGNA~1TXT"; raw[7] = b'0' + n; raw }).collect();
        assert_eq!(&generated_short_name("Long name.txt", &taken).unwrap(), b"LONGN~10TXT");
    }

    #[test]
    fn a_read_only_volume_refuses_writes() {
        let fs = Fat32FileSystem::new(test_image()).unwrap();
        assert!(!fs.writable());
        assert_eq!(fs.write_file("/A.TXT", b"x"), Err(Fat32Error::ReadOnly));
    }

    #[test]
    fn writes_a_new_file_with_a_long_name() {
        let (volume, mut fs) = writable(test_image());
        fs.set_clock(|| 1_795_787_158);
        fs.write_file("/Documents/Firefox Setup.exe", b"MZ downloaded").unwrap();
        assert_eq!(fs.read_file("/Documents/Firefox Setup.exe").unwrap(), b"MZ downloaded");
        assert_eq!(fs.read_file("/Documents/FIREFO~1.EXE").unwrap(), b"MZ downloaded");
        let entry = fs.list("/Documents").unwrap().into_iter().find(|e| e.name == "Firefox Setup.exe").unwrap();
        assert_eq!(entry.size, 13);
        assert_eq!(entry.modified, 1_795_787_158);
        // Seen the same after mounting the image again.
        let again = Fat32FileSystem::new(volume.image()).unwrap();
        assert_eq!(again.read_file("/Documents/firefox setup.exe").unwrap(), b"MZ downloaded");
        // Existing files are untouched.
        assert_eq!(again.read_file("/Documents/readme.txt").unwrap(), b"ok\n");
        assert_eq!(again.read_file("/HELLO.TXT").unwrap().len(), 600);
    }

    #[test]
    fn a_long_name_of_any_characters_is_kept_whole_and_found_in_any_case() {
        // #706: Polish, Japanese and an emoji (a surrogate pair in the long
        // name's UTF-16), as Windows stores them; looked up in capitals as
        // Windows does, of every letter.
        let (volume, fs) = writable(test_image());
        fs.create_dir("/Zażółć 漢字").unwrap();
        fs.write_file("/Zażółć 漢字/gęślą 🐢.txt", b"turtle").unwrap();
        let again = Fat32FileSystem::new(volume.image()).unwrap();
        assert_eq!(names(&again, "/Zażółć 漢字"), ["gęślą 🐢.txt"]);
        assert_eq!(again.read_file("/ZAŻÓŁĆ 漢字/GĘŚLĄ 🐢.TXT").unwrap(), b"turtle");
        let entry = again.list("/Zażółć 漢字").unwrap().into_iter().find(|e| e.name.starts_with('g')).unwrap();
        assert!(entry.short_name.is_ascii(), "{}", entry.short_name);
        // Renamed to another case of its letters, it keeps one entry.
        fs.rename("/Zażółć 漢字/gęślą 🐢.txt", "/ZAŻÓŁĆ 漢字/Gęślą 🐢.txt").unwrap();
        assert_eq!(names(&fs, "/Zażółć 漢字"), ["Gęślą 🐢.txt"]);
        fs.remove("/zażółć 漢字/gęślą 🐢.txt").unwrap();
        fs.remove("/ZAŻÓŁĆ 漢字").unwrap();
        assert!(fs.list("/Zażółć 漢字").is_err());
    }

    #[test]
    fn a_short_upper_case_name_needs_no_long_name() {
        let (volume, fs) = writable(test_image());
        fs.write_file("/NOTES.TXT", b"").unwrap();
        let entries = fs.list("/").unwrap();
        let notes = entries.iter().find(|e| e.name == "NOTES.TXT").unwrap();
        assert_eq!((notes.size, notes.cluster), (0, 0));
        // One slot: the root's fifth, right after HELLO.TXT.
        let image = volume.image();
        let root = 12 * 512;
        assert_eq!(&image[root + 5 * 32..root + 5 * 32 + 11], b"NOTES   TXT");
        assert_eq!(image[root + 6 * 32], 0);
    }

    #[test]
    fn replaces_a_file_and_frees_its_old_clusters() {
        let (volume, fs) = writable(test_image());
        let big: Vec<u8> = (0..2000).map(|i| (i % 253) as u8).collect();
        fs.write_file("/HELLO.TXT", &big).unwrap();
        assert_eq!(fs.read_file("/hello.txt").unwrap(), big);
        let image = volume.image();
        let fat = |cluster: usize| u32::from_le_bytes(image[4 * 512 + cluster * 4..4 * 512 + cluster * 4 + 4].try_into().unwrap());
        // Its old clusters 4 and 5 are free again; the second FAT agrees.
        assert_eq!((fat(4), fat(5)), (0, 0));
        assert_eq!(image[4 * 512..8 * 512], image[8 * 512..12 * 512]);
        // A file in one cluster, then: the freed ones are used again.
        fs.write_file("/HELLO.TXT", b"small").unwrap();
        assert_eq!(fs.read_file("/HELLO.TXT").unwrap(), b"small");
        assert_eq!(fs.list("/").unwrap().iter().filter(|e| e.name.eq_ignore_ascii_case("hello.txt")).count(), 1);
    }

    #[test]
    fn makes_directories_and_files_in_them() {
        let (_volume, fs) = writable(test_image());
        fs.create_dir("/My Downloads").unwrap();
        assert_eq!(fs.create_dir("/my downloads"), Err(Fat32Error::AlreadyExists("/my downloads".into())));
        fs.create_dir("/My Downloads/Inner").unwrap();
        fs.write_file("/My Downloads/Inner/a.bin", &[7u8; 1500]).unwrap();
        assert_eq!(names(&fs, "/My Downloads"), ["Inner"]);
        assert_eq!(fs.read_file("/My Downloads/Inner/a.bin").unwrap(), vec![7u8; 1500]);
        let dir = fs.list("/My Downloads").unwrap();
        assert_eq!(dir[0].name, ".");
        assert_eq!(dir[1].name, "..");
        assert_eq!(dir[1].cluster, 0);
        let inner = fs.list("/My Downloads/Inner").unwrap();
        assert_eq!(inner[1].cluster, dir[0].cluster);
        assert_eq!(fs.write_file("/Missing/a.txt", b"x"), Err(Fat32Error::NotFound("Missing".into())));
        assert!(matches!(fs.write_file("/My Downloads", b"x"), Err(Fat32Error::IsADirectory(_))));
        assert!(matches!(fs.write_file("/a?.txt", b"x"), Err(Fat32Error::InvalidName(_))));
    }

    #[test]
    fn a_full_directory_grows() {
        let (volume, fs) = writable(test_image());
        // A cluster holds 16 slots; each of these names takes 3.
        for i in 0..20 {
            fs.write_file(&format!("/Documents/a file with a long name {i}"), &[i as u8]).unwrap();
        }
        let listed = names(&fs, "/Documents");
        assert_eq!(listed.len(), 22, "{listed:?}");
        for i in 0..20 {
            assert_eq!(fs.read_file(&format!("/Documents/a file with a long name {i}")).unwrap(), [i as u8]);
        }
        let again = Fat32FileSystem::new(volume.image()).unwrap();
        assert_eq!(names(&again, "/Documents").len(), 22);
    }

    #[test]
    fn removes_files_and_empty_directories() {
        let (_volume, fs) = writable(test_image());
        fs.remove("/Documents/a long file name.txt").unwrap();
        assert_eq!(names(&fs, "/Documents"), ["readme.txt"]);
        assert!(matches!(fs.remove("/Documents"), Err(Fat32Error::DirectoryNotEmpty(_))));
        fs.remove("/Documents/readme.txt").unwrap();
        fs.remove("/Documents").unwrap();
        assert_eq!(names(&fs, "/"), ["HELLO.TXT"]);
        assert!(matches!(fs.remove("/Documents"), Err(Fat32Error::NotFound(_))));
        // The freed slots are used again (a long name's and the short one).
        fs.write_file("/Long name.txt", b"x").unwrap();
        assert_eq!(names(&fs, "/"), ["Long name.txt", "HELLO.TXT"]);
    }

    #[test]
    fn renames_and_moves() {
        let (_volume, fs) = writable(test_image());
        fs.write_file("/download.part", b"setup program").unwrap();
        fs.rename("/download.part", "/Documents/Setup Program.exe").unwrap();
        assert_eq!(fs.read_file("/Documents/Setup Program.exe").unwrap(), b"setup program");
        assert!(fs.read_file("/download.part").is_err());
        // Over an existing file: replaced.
        fs.rename("/HELLO.TXT", "/Documents/readme.txt").unwrap();
        assert_eq!(fs.read_file("/Documents/readme.txt").unwrap().len(), 600);
        assert_eq!(names(&fs, "/"), ["Documents"]);
        // Only the case changed.
        fs.rename("/Documents/readme.txt", "/Documents/README.txt").unwrap();
        assert!(names(&fs, "/Documents").contains(&"README.txt".to_string()));
        // A directory moved: its ".." follows.
        fs.create_dir("/Target").unwrap();
        fs.rename("/Documents", "/Target/Docs").unwrap();
        assert_eq!(fs.read_file("/Target/Docs/Setup Program.exe").unwrap(), b"setup program");
        let target = fs.list("/Target").unwrap()[0].cluster;
        assert_eq!(fs.list("/Target/Docs").unwrap()[1].cluster, target);
        assert!(fs.rename("/Target", "/Target/Docs/Inside").is_err());
    }

    /// A volume that counts its reads.
    struct Counting(MemoryVolume, std::sync::atomic::AtomicUsize);

    impl Volume for Counting {
        fn size(&self) -> u64 {
            self.0.size()
        }
        fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<(), Fat32Error> {
            self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.0.read_at(offset, buffer)
        }
        fn writable(&self) -> bool {
            true
        }
        fn write_at(&self, offset: u64, data: &[u8]) -> Result<(), Fat32Error> {
            self.0.write_at(offset, data)
        }
    }

    #[test]
    fn directories_looked_up_again_are_not_read_again() {
        // Every file call walks its path's directories from the root: a
        // program asking about the same deep path again and again (Firefox,
        // its profile a dozen folders down) had each one read and decoded
        // again each time, its threads waiting meanwhile (#79).
        let volume = Arc::new(Counting(MemoryVolume::new(test_image()), Default::default()));
        let fs = Fat32FileSystem::from_volume(volume.clone()).unwrap();
        let reads = || volume.1.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(fs.read_file("/Documents/readme.txt").unwrap(), b"ok\n");
        let before = reads();
        for _ in 0..10 {
            assert!(fs.list("/Documents").unwrap().iter().any(|e| e.name.eq_ignore_ascii_case("readme.txt")));
        }
        assert_eq!(reads(), before, "the directories were read again");
    }

    #[test]
    fn what_is_written_is_seen_by_lookups_made_before() {
        // The directories kept are forgotten when something is written:
        // made, replaced, renamed and removed files show at once.
        let (_, fs) = writable(test_image());
        assert!(!names(&fs, "/Documents").contains(&"new.txt".to_string()));
        fs.write_file("/Documents/new.txt", b"1").unwrap();
        assert!(names(&fs, "/Documents").contains(&"new.txt".to_string()));
        assert_eq!(fs.read_file("/Documents/new.txt").unwrap(), b"1");
        fs.write_file("/Documents/new.txt", b"22").unwrap();
        assert_eq!(fs.read_file("/Documents/new.txt").unwrap(), b"22");
        assert_eq!(fs.list("/Documents").unwrap().into_iter().find(|e| e.name == "new.txt").unwrap().size, 2);
        fs.rename("/Documents/new.txt", "/Documents/old.txt").unwrap();
        let after = names(&fs, "/Documents");
        assert!(after.contains(&"old.txt".to_string()) && !after.contains(&"new.txt".to_string()), "{after:?}");
        fs.create_dir("/Documents/Inside").unwrap();
        assert!(names(&fs, "/Documents/Inside").is_empty());
        fs.write_file("/Documents/Inside/a.txt", b"a").unwrap();
        assert_eq!(names(&fs, "/Documents/Inside"), ["a.txt"]);
        fs.remove("/Documents/old.txt").unwrap();
        assert!(!names(&fs, "/Documents").contains(&"old.txt".to_string()));
        assert!(fs.read_file("/Documents/old.txt").is_err());
    }

    #[test]
    fn a_write_forgets_only_the_directories_it_changes() {
        // Firefox's first run stores a file per record in one IndexedDB
        // folder, a dozen folders down; forgetting every directory kept at
        // each write made every lookup after it read the whole path again
        // (#93).
        let volume = Arc::new(Counting(MemoryVolume::new(test_image()), Default::default()));
        let fs = Fat32FileSystem::from_volume(volume.clone()).unwrap();
        let reads = || volume.1.load(std::sync::atomic::Ordering::SeqCst);
        fs.create_dir("/Busy").unwrap();
        assert_eq!(fs.read_file("/Documents/readme.txt").unwrap(), b"ok\n");
        for i in 0..20 {
            fs.write_file(&alloc::format!("/Busy/{i}"), b"record").unwrap();
            fs.remove(&alloc::format!("/Busy/{i}")).ok();
            fs.write_file(&alloc::format!("/Busy/{i}"), b"record").unwrap();
            let before = reads();
            assert_eq!(fs.entry("/Documents/readme.txt").unwrap().size, 3);
            assert_eq!(reads(), before, "a directory the write did not change was read again");
        }
        assert_eq!(names(&fs, "/Busy").len(), 20);
    }

    #[test]
    fn a_directory_given_back_is_not_remembered_for_its_clusters() {
        // A removed directory's cluster goes to the next one made: the new
        // one is empty, not the old one's entries.
        let (_, fs) = writable(test_image());
        fs.create_dir("/Old").unwrap();
        fs.write_file("/Old/a.txt", b"a").unwrap();
        assert_eq!(names(&fs, "/Old"), ["a.txt"]);
        fs.remove("/Old/a.txt").unwrap();
        assert!(names(&fs, "/Old").is_empty());
        fs.remove("/Old").unwrap();
        fs.create_dir("/New").unwrap();
        assert!(names(&fs, "/New").is_empty());
        fs.write_file("/New/b.txt", b"b").unwrap();
        assert_eq!(names(&fs, "/New"), ["b.txt"]);
        assert!(fs.entry("/Old").is_err());
    }

    #[test]
    fn an_entry_is_found_without_listing_its_directory() {
        let (_, fs) = writable(test_image());
        let entry = fs.entry("/DOCUMENTS/README.TXT").unwrap();
        assert_eq!(entry.name, "readme.txt", "the name as the directory spells it");
        assert_eq!(fs.entry("/documents/readme~1.txt").unwrap().name, "readme.txt", "by its 8.3 alias");
        assert!(fs.entry("/Documents").unwrap().is_directory());
        assert!(matches!(fs.entry("/Documents/missing.txt"), Err(Fat32Error::NotFound(_))));
        assert!(fs.entry("/").is_err());
    }

    #[test]
    fn a_deleted_long_name_is_gone_with_all_its_slots() {
        // Its slots are marked in one write now (each a disk command).
        let (_, fs) = writable(test_image());
        fs.write_file("/Documents/a rather long file name.sqlite-journal", b"j").unwrap();
        fs.remove("/Documents/a rather long file name.sqlite-journal").unwrap();
        assert!(!names(&fs, "/Documents").iter().any(|n| n.ends_with("journal")));
        fs.write_file("/Documents/again.txt", b"x").unwrap();
        assert!(names(&fs, "/Documents").contains(&"again.txt".to_string()));
    }

    #[test]
    fn a_path_is_spelled_as_stored_in_one_walk() {
        // Every file call translates its path to the drive's spelling: the
        // folders are walked once, matching any case or an 8.3 alias, and
        // what is not there is left to the caller.
        let (_, fs) = writable(test_image());
        fs.create_dir("/Documents/Deep Folder").unwrap();
        fs.write_file("/Documents/Deep Folder/Record.bin", b"r").unwrap();
        assert_eq!(fs.spell("", &["DOCUMENTS", "deep folder", "record.BIN"]), ["Documents", "Deep Folder", "Record.bin"]);
        assert_eq!(fs.spell("/", &["documents", "readme~1.txt"]), ["Documents", "readme.txt"]);
        assert_eq!(fs.spell("documents", &["DEEP FOLDER", "missing", "x"]), ["Deep Folder"]);
        assert_eq!(fs.spell("", &["Documents", "readme.txt", "inside a file"]), ["Documents", "readme.txt"]);
        assert!(fs.spell("/nowhere", &["a"]).is_empty());
        assert!(fs.spell("/Documents/readme.txt", &["a"]).is_empty());
    }

    /// A volume of 512 one-sector clusters (as make-disk.py lays it out)
    /// with a few files, then filled up with one more.
    fn full_volume() -> (Arc<MemoryVolume>, Fat32FileSystem) {
        let (volume, fs) = writable(super::super::format(600, 1, "OTW-C"));
        fs.create_dir("/WINDOWS").unwrap();
        fs.create_dir("/WINDOWS/FONTS").unwrap();
        fs.write_file("/WINDOWS/FONTS/LiberationMono-Bold.ttf", &pattern(3000, 1)).unwrap();
        fs.write_file("/WINDOWS/FONTS/other.ttf", &pattern(1500, 2)).unwrap();
        let free = fs.free_cluster_count().unwrap() as usize;
        fs.write_file("/filler.bin", &pattern(free * 512, 3)).unwrap();
        assert_eq!(fs.free_cluster_count().unwrap(), 0);
        (volume, fs)
    }

    fn pattern(len: usize, seed: u8) -> Vec<u8> {
        (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
    }

    fn assert_sound(fs: &Fat32FileSystem) {
        let report = fs.check().unwrap();
        assert!(report.clean(), "{report:?}");
    }

    #[test]
    fn a_file_is_replaced_on_a_full_volume_in_its_own_clusters() {
        // make image died replacing a 308,068-byte font with a 307,996-byte
        // one on a drive C: with 0.3 MiB free: the new data was written
        // beside the old, which needs room for both (#125).
        let (_, fs) = full_volume();
        let font = "/WINDOWS/FONTS/LiberationMono-Bold.ttf";
        let first = fs.entry(font).unwrap().cluster;
        // A little smaller, the same number of clusters.
        fs.write_file(font, &pattern(2950, 4)).unwrap();
        assert_eq!(fs.read_file(font).unwrap(), pattern(2950, 4));
        assert_eq!(fs.entry(font).unwrap().cluster, first, "in its own clusters");
        assert_sound(&fs);
        // Much smaller: what it no longer needs is free again.
        fs.write_file(font, &pattern(1000, 5)).unwrap();
        assert_eq!(fs.read_file(font).unwrap(), pattern(1000, 5));
        assert_eq!(fs.free_cluster_count().unwrap(), 4);
        assert_sound(&fs);
        // Larger by what is free: it grows into it.
        fs.write_file(font, &pattern(3000, 6)).unwrap();
        assert_eq!(fs.read_file(font).unwrap(), pattern(3000, 6));
        assert_eq!(fs.free_cluster_count().unwrap(), 0);
        assert_sound(&fs);
        // Larger than that: refused, and the file is as it was.
        assert_eq!(fs.write_file(font, &pattern(3600, 7)), Err(Fat32Error::Full));
        assert_eq!(fs.read_file(font).unwrap(), pattern(3000, 6));
        assert_sound(&fs);
        // Emptied: every cluster back.
        fs.write_file(font, b"").unwrap();
        assert_eq!(fs.free_cluster_count().unwrap(), 6);
        assert_sound(&fs);
        // The others are untouched.
        assert_eq!(fs.read_file("/WINDOWS/FONTS/other.ttf").unwrap(), pattern(1500, 2));
    }

    #[test]
    fn with_room_a_replaced_file_is_still_written_beside_the_old() {
        // The copy beside the old one keeps the old contents whole if the
        // write is cut off: kept wherever there is room for it.
        let (_, fs) = writable(super::super::format(600, 1, "OTW-C"));
        fs.write_file("/a.bin", &pattern(2000, 1)).unwrap();
        let first = fs.entry("/a.bin").unwrap().cluster;
        fs.write_file("/a.bin", &pattern(2000, 2)).unwrap();
        assert_ne!(fs.entry("/a.bin").unwrap().cluster, first);
        assert_eq!(fs.read_file("/a.bin").unwrap(), pattern(2000, 2));
        assert_sound(&fs);
    }

    #[test]
    fn a_replacement_cut_off_part_way_leaves_the_volume_sound() {
        // Every write the in-place replacement makes, cut off after each
        // one in turn: the volume checks clean (at most clusters lost),
        // and the file reads as one of its sizes.
        struct Cut(MemoryVolume, std::sync::atomic::AtomicUsize);
        impl Volume for Cut {
            fn size(&self) -> u64 {
                self.0.size()
            }
            fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<(), Fat32Error> {
                self.0.read_at(offset, buffer)
            }
            fn writable(&self) -> bool {
                true
            }
            fn write_at(&self, offset: u64, data: &[u8]) -> Result<(), Fat32Error> {
                if self.1.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                    self.1.store(0, std::sync::atomic::Ordering::SeqCst);
                    return Err(Fat32Error::Io("cut off"));
                }
                self.0.write_at(offset, data)
            }
        }
        let font = "/WINDOWS/FONTS/LiberationMono-Bold.ttf";
        let (full, fs) = full_volume();
        fs.remove("/WINDOWS/FONTS/other.ttf").unwrap();
        let three_free = full.image();
        let (full, _) = full_volume();
        // Smaller in as many clusters; much smaller; larger.
        for (image, size, seed) in [(full.image(), 2950, 8), (full.image(), 1000, 9), (three_free, 4000, 10)] {
            let mut cut_at = 0;
            loop {
                let volume = Arc::new(Cut(MemoryVolume::new(image.clone()), std::sync::atomic::AtomicUsize::new(cut_at)));
                let fs = Fat32FileSystem::from_volume(volume.clone()).unwrap();
                let done = fs.write_file(font, &pattern(size, seed)).is_ok();
                let after = Fat32FileSystem::new(volume.0.image()).unwrap();
                let report = after.check().unwrap();
                // At most a chain longer than the file's size, between the
                // size set and the chain cut (or the chain grown and the
                // size set): the file reads whole, and fsck trims it. Or
                // the second FAT behind the first, cut off between them
                // (as with every FAT change: fsck goes by the first).
                let longer = |p: &String| {
                    p.starts_with(font) && (p.contains(" bytes in 6 clusters") || p.contains(" bytes in 8 clusters"))
                        || p.starts_with("FAT copy 1 differs")
                };
                assert!(report.problems.iter().all(longer), "cut after {cut_at} writes: {report:?}");
                let length = after.read_file(font).unwrap().len();
                assert!(length == 3000 || length == size, "cut after {cut_at} writes: {length} bytes");
                if done {
                    assert_eq!(after.read_file(font).unwrap(), pattern(size, seed));
                    assert!(report.clean(), "{report:?}");
                    break;
                }
                cut_at += 1;
            }
            assert!(cut_at > 1);
        }
    }

    #[test]
    fn a_check_finds_what_is_wrong() {
        let (volume, fs) = full_volume();
        let report = fs.check().unwrap();
        assert!(report.clean(), "{report:?}");
        assert_eq!((report.files, report.directories, report.free_clusters), (3, 3, 0));
        // The test image's two files share a cluster.
        let shared = Fat32FileSystem::new(super::super::tests::test_image()).unwrap().check().unwrap();
        assert!(shared.problems.iter().any(|p| p.contains("in another chain")), "{shared:?}");
        // The FAT copies disagree; a cluster is lost; FSInfo is wrong.
        let mut image = volume.image();
        let fat_sectors = u32::from_le_bytes(image[36..40].try_into().unwrap()) as usize;
        let second = (32 + fat_sectors) * 512;
        image[second + 8 * 4] ^= 1;
        image[512 + 488..512 + 492].copy_from_slice(&7u32.to_le_bytes());
        let broken = Fat32FileSystem::new(image.clone()).unwrap().check().unwrap();
        assert!(broken.problems.iter().any(|p| p.contains("FAT copy 1 differs")), "{broken:?}");
        assert!(broken.problems.iter().any(|p| p.contains("FSInfo says 7")), "{broken:?}");
        // A file's last cluster marked free: its chain is short.
        let fs = Fat32FileSystem::new(volume.image()).unwrap();
        let other = fs.entry("/WINDOWS/FONTS/other.ttf").unwrap().cluster as usize;
        let mut image = volume.image();
        for copy in 0..2 {
            let at = (32 + copy * fat_sectors) * 512 + other * 4;
            image[at..at + 4].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes());
        }
        let short = Fat32FileSystem::new(image).unwrap().check().unwrap();
        assert!(short.problems.iter().any(|p| p.contains("other.ttf: 1500 bytes in 1 clusters, not 3")), "{short:?}");
        assert_eq!(short.lost_clusters, 2);
    }

    /// A 1 MiB volume as make-disk.py lays one out, with `EFI/BOOT` and
    /// `EFI/OTW`.
    fn esp() -> (Arc<MemoryVolume>, Fat32FileSystem) {
        let (volume, fs) = writable(crate::fat32::format(2048, 1, "OTW"));
        for dir in ["EFI", "EFI/BOOT", "EFI/OTW"] {
            fs.create_dir(dir).unwrap();
        }
        (volume, fs)
    }

    #[test]
    fn a_link_names_the_same_clusters_and_takes_no_room() {
        let (_, fs) = esp();
        let new: Vec<u8> = (0..20_000u32).map(|i| (i * 7) as u8).collect();
        fs.write_file("EFI/OTW/STAGED.EFI", &new).unwrap();
        fs.write_file("EFI/BOOT/BOOTX64.EFI", b"the old kernel").unwrap();
        let free = fs.free_cluster_count().unwrap();
        // Over a file: it holds the other's data; its own is given back
        // only when asked.
        fs.link("EFI/BOOT/BOOTX64.EFI", "EFI/OTW/PREVIOUS.EFI", false).unwrap();
        fs.link("EFI/OTW/STAGED.EFI", "EFI/BOOT/BOOTX64.EFI", false).unwrap();
        assert_eq!(fs.free_cluster_count().unwrap(), free, "nothing written but entries");
        assert_eq!(fs.read_file("EFI/BOOT/BOOTX64.EFI").unwrap(), new);
        assert_eq!(fs.read_file("EFI/OTW/PREVIOUS.EFI").unwrap(), b"the old kernel");
        assert_eq!(fs.first_cluster("EFI/BOOT/BOOTX64.EFI"), fs.first_cluster("EFI/OTW/STAGED.EFI"));
        assert!(fs.check().unwrap().problems.iter().any(|p| p.contains("in another chain")), "two names, one chain");
        // Linking again changes nothing.
        fs.link("EFI/OTW/STAGED.EFI", "EFI/BOOT/BOOTX64.EFI", true).unwrap();
        assert_eq!(fs.read_file("EFI/OTW/PREVIOUS.EFI").unwrap(), b"the old kernel");
        // Forgetting a name keeps the clusters for the other.
        fs.forget("EFI/OTW/STAGED.EFI").unwrap();
        assert!(fs.read_file("EFI/OTW/STAGED.EFI").is_err());
        assert_eq!(fs.read_file("EFI/BOOT/BOOTX64.EFI").unwrap(), new);
        assert_eq!(fs.free_cluster_count().unwrap(), free);
        let report = fs.check().unwrap();
        assert!(report.clean(), "{report:?}");
        // With `free_old`, what the target held is given back.
        fs.write_file("EFI/OTW/A.TXT", &[1; 3000]).unwrap();
        fs.write_file("EFI/OTW/B.TXT", &[2; 1000]).unwrap();
        let before = fs.free_cluster_count().unwrap();
        fs.link("EFI/OTW/B.TXT", "EFI/OTW/A.TXT", true).unwrap();
        assert_eq!(fs.free_cluster_count().unwrap(), before + 6);
        fs.forget("EFI/OTW/B.TXT").unwrap();
        assert_eq!(fs.read_file("EFI/OTW/A.TXT").unwrap(), [2; 1000]);
        assert!(fs.check().unwrap().clean());
        // A name forgotten with nothing else holding its clusters: they
        // are lost, until given back.
        fs.write_file("EFI/OTW/C.BIN", &[3; 5000]).unwrap();
        let before = fs.free_cluster_count().unwrap();
        fs.forget("EFI/OTW/C.BIN").unwrap();
        assert_eq!(fs.check().unwrap().lost_clusters, 10);
        assert_eq!(fs.free_lost_clusters().unwrap(), 10);
        assert_eq!(fs.free_cluster_count().unwrap(), before + 10);
        assert!(fs.check().unwrap().clean());
        assert_eq!(fs.free_lost_clusters().unwrap(), 0, "a link's clusters are reached");
        assert_eq!(fs.read_file("EFI/BOOT/BOOTX64.EFI").unwrap(), new);
        // Directories are neither linked nor forgotten.
        assert!(fs.link("EFI/OTW", "EFI/X", false).is_err());
        assert!(fs.forget("EFI/BOOT").is_err());
        assert_eq!(fs.allocated(0), 0);
        assert_eq!(fs.allocated(1), 512);
        assert_eq!(fs.allocated(1025), 1536);
    }
}
