//! Writing an NTFS volume: files made, replaced, removed and renamed,
//! directories made and removed.
//!
//! What is kept consistent: the $MFT's bitmap and the volume's $Bitmap
//! (clusters and records are marked used before anything points at them
//! and freed only after nothing does), directory indexes (laid out again
//! as a B-tree, with index blocks added as they fill), each file's
//! $STANDARD_INFORMATION and $FILE_NAME, the $MFTMirr. NTFS's own journal
//! is not written: instead the volume is marked dirty for the time a
//! change takes, so a change cut short by a crash makes Windows check the
//! volume (and OTW mount it read-only) rather than trust it.
//!
//! Files with attributes in several records (an attribute list), encrypted
//! files, and the volume's metafiles are not changed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::cmp::Ordering;

use super::index::{self, IndexEntry, IndexRoot, Node};
use super::record::*;
use super::{normalize_path, nt_time, Inode, NtfsError, NtfsFileSystem, Run, BITMAP_RECORD, FIRST_USER_RECORD, MFT_RECORD, REF_MASK, VOLUME_DIRTY, VOLUME_RECORD};

/// Where new user records are looked for first (as ntfs-3g does).
const FIRST_NEW_RECORD: u64 = 64;
/// Records the MFT grows by at a time.
const MFT_GROWTH_RECORDS: u64 = 64;

/// What writers share.
#[derive(Default)]
pub(crate) struct WriteState {
    /// Where to look for a free cluster first.
    next_cluster: u64,
    /// Something was written to the volume since it was mounted.
    written: bool,
    /// A change failed part way: nothing more is written.
    broken: bool,
    /// The volume was marked dirty after a lost write or flush.
    left_dirty: bool,
    /// A failure to mark it dirty after a loss was already reported.
    reported: bool,
}

fn i30() -> Vec<u16> {
    "$I30".encode_utf16().collect()
}

/// A record being changed: its header and its attributes (each with its
/// bytes as read, while unchanged).
#[derive(Clone)]
pub(crate) struct RecordImage {
    pub number: u64,
    header: Vec<u8>,
    pub flags: u16,
    pub sequence: u16,
    pub links: u16,
    pub base: u64,
    pub next_instance: u16,
    pub attrs: Vec<(Attr, Option<Vec<u8>>)>,
}

impl RecordImage {
    /// An empty record (in use or not).
    pub fn fresh(number: u64, record_size: usize, sequence: u16, flags: u16) -> Self {
        let usa_count = record_size / FIXUP_STRIDE + 1;
        let attrs_offset = round8(0x30 + usa_count * 2);
        let mut header = vec![0u8; attrs_offset];
        header[0..4].copy_from_slice(b"FILE");
        put_u16(&mut header, 4, 0x30);
        put_u16(&mut header, 6, usa_count as u16);
        put_u16(&mut header, 0x14, attrs_offset as u16);
        put_u16(&mut header, 0x30, 1);
        Self { number, header, flags, sequence, links: 0, base: 0, next_instance: 0, attrs: Vec::new() }
    }

    pub fn parse(number: u64, record: &[u8], total_clusters: u64) -> Result<Self, NtfsError> {
        let header = record_header(record)?;
        let mut attrs = Vec::new();
        for (offset, length) in attribute_spans(record, &header)? {
            let raw = &record[offset..offset + length];
            attrs.push((parse_attribute(raw, number, total_clusters)?, Some(raw.to_vec())));
        }
        Ok(Self {
            number,
            header: record[..header.attrs_offset].to_vec(),
            flags: header.flags,
            sequence: header.sequence,
            links: header.links,
            base: header.base,
            next_instance: header.next_instance,
            attrs,
        })
    }

    fn position(&self, kind: u32, name: &[u16]) -> Option<usize> {
        self.attrs.iter().position(|(a, _)| a.kind == kind && a.named(name))
    }

    pub fn get(&self, kind: u32, name: &[u16]) -> Option<&Attr> {
        self.position(kind, name).map(|i| &self.attrs[i].0)
    }

    /// Put an attribute in (replacing one of its kind and name).
    pub fn set(&mut self, mut attr: Attr) {
        attr.record = self.number;
        match self.position(attr.kind, &attr.name) {
            Some(i) => {
                attr.instance = self.attrs[i].0.instance;
                self.attrs[i] = (attr, None);
            }
            None => self.add(attr),
        }
    }

    /// Add an attribute (another of its kind: a file name).
    pub fn add(&mut self, mut attr: Attr) {
        attr.record = self.number;
        attr.instance = self.next_instance;
        self.next_instance = self.next_instance.wrapping_add(1);
        self.attrs.push((attr, None));
    }

    pub fn remove(&mut self, kind: u32, name: &[u16]) -> Option<Attr> {
        self.position(kind, name).map(|i| self.attrs.remove(i).0)
    }

    /// The record's bytes (fixups not yet applied).
    pub fn build(&self, record_size: usize) -> Result<Vec<u8>, NtfsError> {
        let mut order: Vec<usize> = (0..self.attrs.len()).collect();
        order.sort_by(|&a, &b| {
            let (x, y) = (&self.attrs[a].0, &self.attrs[b].0);
            x.kind.cmp(&y.kind).then_with(|| x.name.cmp(&y.name))
        });
        let mut record = vec![0u8; record_size];
        record[..self.header.len()].copy_from_slice(&self.header);
        let mut at = self.header.len();
        for i in order {
            let (attr, raw) = &self.attrs[i];
            let bytes = match raw {
                Some(raw) => raw.clone(),
                None => build_attribute(attr),
            };
            if at + bytes.len() + 8 > record_size {
                return Err(NtfsError::Full);
            }
            record[at..at + bytes.len()].copy_from_slice(&bytes);
            at += bytes.len();
        }
        put_u32(&mut record, at, ATTR_END);
        at += 8;
        put_u16(&mut record, 0x10, self.sequence);
        put_u16(&mut record, 0x12, self.links);
        put_u16(&mut record, 0x16, self.flags);
        put_u32(&mut record, 0x18, at as u32);
        put_u32(&mut record, 0x1c, record_size as u32);
        put_u64(&mut record, 0x20, self.base);
        put_u16(&mut record, 0x28, self.next_instance);
        if u16_at(&record, 4)? >= 0x30 {
            put_u32(&mut record, 0x2c, self.number as u32);
        }
        Ok(record)
    }

    /// The bytes it would take.
    pub fn fits(&self, record_size: usize) -> bool {
        self.build(record_size).is_ok()
    }
}

/// Whether `name` may name a file.
fn valid_name(name: &str) -> Result<Vec<u16>, NtfsError> {
    let units: Vec<u16> = name.encode_utf16().collect();
    let bad = name.is_empty()
        || name == "."
        || name == ".."
        || units.len() > 255
        || name.chars().any(|c| (c as u32) < 0x20 || "\"*/:<>?\\|".contains(c));
    if bad {
        return Err(NtfsError::InvalidName(name.to_string()));
    }
    Ok(units)
}

/// The namespace a new name goes in: Win32 and DOS at once for an 8.3
/// name in capitals, Win32 otherwise (no DOS name is made).
fn namespace_for(name: &str) -> u8 {
    let (base, ext) = match name.rsplit_once('.') {
        Some((b, e)) => (b, e),
        None => (name, ""),
    };
    let dos_char = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || "!#$%&'()-@^_`{}~".contains(c);
    let dos = !base.is_empty() && base.len() <= 8 && ext.len() <= 3 && !(name.ends_with('.')) && base.chars().all(dos_char) && ext.chars().all(dos_char);
    if dos { NAMESPACE_WIN32_AND_DOS } else { NAMESPACE_WIN32 }
}

/// The parts of an 8.3 name Windows would make from a long one: the
/// base (capitals, without spaces, dots or characters DOS lacks) and up to
/// three characters of the extension.
pub(super) fn dos_basis(name: &str) -> (String, String) {
    let clean = |part: &str| -> String {
        part.chars()
            .filter(|c| *c != ' ' && *c != '.')
            .map(|c| if c.is_ascii_alphanumeric() || "!#$%&'()-@^_`{}~".contains(c) { c.to_ascii_uppercase() } else { '_' })
            .collect()
    };
    let trimmed = name.trim_start_matches('.');
    let (base, ext) = match trimmed.rsplit_once('.') {
        Some((base, ext)) => (clean(base), clean(ext)),
        None => (clean(trimmed), String::new()),
    };
    (if base.is_empty() { "_".into() } else { base }, ext.chars().take(3).collect())
}

/// Errors that come from checking what was asked, before anything is
/// written.
fn is_refusal(error: &NtfsError) -> bool {
    matches!(
        error,
        NtfsError::NotFound(_)
            | NtfsError::NotADirectory(_)
            | NtfsError::IsADirectory(_)
            | NtfsError::AlreadyExists(_)
            | NtfsError::DirectoryNotEmpty(_)
            | NtfsError::InvalidName(_)
            | NtfsError::ReparsePoint(..)
            | NtfsError::ReadOnly(_)
            | NtfsError::Unsupported(_)
            | NtfsError::Full
    )
}

/// A file found by its path, for changing.
struct Found {
    inode: Inode,
    /// The name it was found by.
    name: FileName,
    parent: Inode,
}

impl NtfsFileSystem {
    fn now(&self) -> u64 {
        nt_time((self.clock)())
    }

    // ── Records ──

    /// Write a record (fixups applied), to the $MFTMirr too for the first.
    pub(crate) fn write_record(&self, number: u64, record: &[u8]) -> Result<(), NtfsError> {
        let mut bytes = record.to_vec();
        prepare_fixups(&mut bytes)?;
        let (runs, size) = self.lock_mft().clone();
        let rs = self.record_size as u64;
        if (number + 1) * rs > size {
            return Err(corrupt("a record beyond the MFT"));
        }
        self.write_runs(&runs, number * rs, &bytes)?;
        if number < self.mirror_records {
            self.volume.write_at(self.mftmirr_lcn * self.cluster_size as u64 + number * rs, &bytes)?;
        }
        Ok(())
    }

    pub(super) fn image(&self, number: u64) -> Result<RecordImage, NtfsError> {
        RecordImage::parse(number, &self.read_record(number)?, self.total_clusters)
    }

    pub(super) fn store(&self, image: &RecordImage) -> Result<(), NtfsError> {
        let record = image.build(self.record_size as usize)?;
        self.write_record(image.number, &record)
    }

    /// Write `data` at `offset` of a stream of `runs` (no sparse parts).
    pub(super) fn write_runs(&self, runs: &[Run], offset: u64, data: &[u8]) -> Result<(), NtfsError> {
        let cs = self.cluster_size as u64;
        let mut done = 0usize;
        while done < data.len() {
            let at = offset + done as u64;
            let vcn = at / cs;
            let run = runs.iter().find(|r| r.vcn <= vcn && vcn < r.vcn + r.len).ok_or_else(|| corrupt("a write beyond a stream's runs"))?;
            let lcn = run.lcn.ok_or_else(|| NtfsError::Unsupported("writing into a sparse part".into()))?;
            let n = (((run.vcn + run.len) * cs - at) as usize).min(data.len() - done);
            self.volume.write_at(lcn * cs + (at - run.vcn * cs), &data[done..done + n])?;
            done += n;
        }
        Ok(())
    }

    /// Change bytes of an attribute's stream in place.
    fn write_attr(&self, attr: &Attr, offset: u64, data: &[u8]) -> Result<(), NtfsError> {
        match &attr.value {
            AttrValue::NonResident(nr) => self.write_runs(&nr.runs, offset, data),
            AttrValue::Resident(_) => Err(corrupt("a resident attribute written as a stream")),
        }
    }

    // ── Volume state ──

    /// Read $Volume's record (from $MFTMirr if its copy in $MFT was torn).
    fn volume_image(&self) -> Result<RecordImage, NtfsError> {
        match self.image(VOLUME_RECORD) {
            Ok(image) => Ok(image),
            Err(_) if VOLUME_RECORD < self.mirror_records => {
                let rs = self.record_size as usize;
                let mut record = vec![0u8; rs];
                self.volume.read_at(self.mftmirr_lcn * self.cluster_size as u64 + VOLUME_RECORD * rs as u64, &mut record)?;
                apply_fixups(&mut record, b"FILE")?;
                RecordImage::parse(VOLUME_RECORD, &record, self.total_clusters)
            }
            Err(error) => Err(error),
        }
    }

    /// Set or clear the dirty flag in $VOLUME_INFORMATION on the volume.
    fn write_dirty(&self, dirty: bool) -> Result<(), NtfsError> {
        let mut image = self.volume_image()?;
        let mut info = image.get(ATTR_VOLUME_INFORMATION, &[]).and_then(Attr::resident).ok_or_else(|| corrupt("$Volume without its information"))?.to_vec();
        if info.len() < 12 {
            return Err(corrupt("$VOLUME_INFORMATION cut short"));
        }
        let flags = u16_at(&info, 10)?;
        let flags = if dirty { flags | VOLUME_DIRTY } else { flags & !VOLUME_DIRTY };
        put_u16(&mut info, 10, flags);
        let mut attr = image.get(ATTR_VOLUME_INFORMATION, &[]).unwrap().clone();
        attr.value = AttrValue::Resident(info);
        image.set(attr);
        self.store(&image)
    }

    fn mark_dirty(&self, dirty: bool) -> Result<(), NtfsError> {
        self.write_dirty(dirty)?;
        self.volume.flush()?;
        Ok(())
    }

    /// Mark the volume dirty on its disk (without scheduling another lazy
    /// flush) when something written to it may not have reached the
    /// medium (#2881), and stop writing more to it. `None` when nothing
    /// was written to it, nothing was lost, or it was already marked.
    pub fn mark_dirty_after_loss(&self) -> Option<Result<(), NtfsError>> {
        if self.read_only.is_some() {
            return None;
        }
        let mut state = self.writer.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !state.written || !self.volume.lost_writes() || state.left_dirty {
            return None;
        }
        state.broken = true;
        match self.write_dirty(true) {
            Ok(()) => {
                state.left_dirty = true;
                Some(Ok(()))
            }
            Err(error) if !state.reported => {
                state.reported = true;
                Some(Err(error))
            }
            Err(_) => None,
        }
    }

    /// Carry out a change: one writer at a time, the volume dirty while it
    /// is under way, nothing more written after a change failed part way.
    pub(super) fn change<T>(&self, op: impl FnOnce(&mut WriteState) -> Result<T, NtfsError>) -> Result<T, NtfsError> {
        if let Some(why) = &self.read_only {
            return Err(NtfsError::ReadOnly(why.clone()));
        }
        let mut state = self.writer.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.broken {
            return Err(NtfsError::ReadOnly("an earlier change failed part way".into()));
        }
        if self.volume.lost_writes() {
            // An earlier change was taken as done, and may not be on the
            // disk (#2872): left dirty, for Windows to check.
            state.broken = true;
            let _ = self.mark_dirty(true);
            return Err(NtfsError::ReadOnly("some of what was written to it did not reach the disk".into()));
        }
        state.written = true;
        self.mark_dirty(true)?;
        match op(&mut state) {
            Ok(value) => {
                self.volume.flush()?;
                self.mark_dirty(false)?;
                Ok(value)
            }
            Err(error) if is_refusal(&error) => {
                // Nothing was written.
                self.mark_dirty(false)?;
                Err(error)
            }
            Err(error) => {
                state.broken = true;
                Err(error)
            }
        }
    }

    // ── Bitmaps ──

    /// The $Bitmap's data.
    fn cluster_bitmap(&self) -> Result<Attr, NtfsError> {
        let attr = self.inode(BITMAP_RECORD)?.stream(ATTR_DATA, &[])?.ok_or_else(|| corrupt("$Bitmap without data"))?;
        if attr.size() * 8 < self.total_clusters || matches!(attr.value, AttrValue::Resident(_)) {
            return Err(corrupt("$Bitmap smaller than the volume"));
        }
        Ok(attr)
    }

    /// Set (`used`) or clear the bits of runs in $Bitmap.
    pub(super) fn mark_clusters(&self, runs: &[Run], used: bool) -> Result<(), NtfsError> {
        let bitmap = self.cluster_bitmap()?;
        for run in runs {
            let Some(lcn) = run.lcn else { continue };
            if lcn + run.len > self.total_clusters {
                return Err(corrupt("clusters beyond the volume"));
            }
            let first_byte = lcn / 8;
            let last_byte = (lcn + run.len - 1) / 8;
            let mut bytes = self.read_attr(&bitmap, first_byte, (last_byte - first_byte + 1) as usize)?;
            for cluster in lcn..lcn + run.len {
                let byte = (cluster / 8 - first_byte) as usize;
                let bit = 1u8 << (cluster % 8);
                if used {
                    bytes[byte] |= bit;
                } else {
                    bytes[byte] &= !bit;
                }
            }
            self.write_attr(&bitmap, first_byte, &bytes)?;
        }
        Ok(())
    }

    /// Find and mark `count` free clusters: one run if there is room for
    /// it, from `near` on if given; pieces otherwise.
    pub(super) fn allocate(&self, state: &mut WriteState, count: u64, near: Option<u64>) -> Result<Vec<Run>, NtfsError> {
        if count == 0 {
            return Ok(Vec::new());
        }
        let bitmap = self.cluster_bitmap()?;
        let total = self.total_clusters;
        let start = near.unwrap_or(state.next_cluster).min(total);
        const CHUNK: u64 = 64 * 1024;
        let mut pieces: Vec<(u64, u64)> = Vec::new();
        let mut gathered = 0u64;
        let mut contiguous: Option<(u64, u64)> = None;
        // From the start to the end, then from 0 to the start.
        'scan: for (from, to) in [(start, total), (0, start)] {
            let mut cluster = from;
            let mut extent: Option<(u64, u64)> = None;
            while cluster < to {
                let byte = cluster / 8;
                let n = CHUNK.min(to.div_ceil(8) - byte);
                let bytes = self.read_attr(&bitmap, byte, n as usize)?;
                let chunk_end = ((byte + n) * 8).min(to);
                while cluster < chunk_end {
                    let b = bytes[(cluster / 8 - byte) as usize];
                    if cluster % 8 == 0 && b == 0xff && cluster + 8 <= chunk_end {
                        if let Some(e) = extent.take() {
                            Self::consider(e, count, &mut pieces, &mut gathered, &mut contiguous);
                        }
                        cluster += 8;
                        continue;
                    }
                    if b & (1 << (cluster % 8)) == 0 {
                        let e = match extent {
                            Some((s, l)) => (s, l + 1),
                            None => (cluster, 1),
                        };
                        extent = Some(e);
                        if e.1 >= count {
                            contiguous = Some(e);
                            break 'scan;
                        }
                    } else if let Some(e) = extent.take() {
                        Self::consider(e, count, &mut pieces, &mut gathered, &mut contiguous);
                    }
                    cluster += 1;
                }
            }
            if let Some(e) = extent.take() {
                Self::consider(e, count, &mut pieces, &mut gathered, &mut contiguous);
            }
        }
        let chosen: Vec<(u64, u64)> = match contiguous {
            Some((s, _)) => vec![(s, count)],
            None if gathered >= count => {
                let mut left = count;
                let mut out = Vec::new();
                for (s, l) in pieces {
                    if left == 0 {
                        break;
                    }
                    let take = l.min(left);
                    out.push((s, take));
                    left -= take;
                }
                out
            }
            None => return Err(NtfsError::Full),
        };
        let mut runs = Vec::new();
        let mut vcn = 0;
        for (lcn, len) in chosen {
            runs.push(Run { vcn, lcn: Some(lcn), len });
            vcn += len;
        }
        self.mark_clusters(&runs, true)?;
        if let Some(last) = runs.last() {
            state.next_cluster = last.lcn.unwrap() + last.len;
        }
        Ok(runs)
    }

    fn consider(extent: (u64, u64), count: u64, pieces: &mut Vec<(u64, u64)>, gathered: &mut u64, contiguous: &mut Option<(u64, u64)>) {
        if extent.1 >= count {
            contiguous.get_or_insert(extent);
        } else if *gathered < count {
            pieces.push(extent);
            *gathered += extent.1;
        }
    }

    /// The $MFT's record bitmap.
    fn record_bitmap(&self) -> Result<Attr, NtfsError> {
        self.inode(MFT_RECORD)?.stream(ATTR_BITMAP, &[])?.ok_or_else(|| corrupt("$MFT without its bitmap"))
    }

    pub(super) fn set_record_bit(&self, number: u64, used: bool) -> Result<(), NtfsError> {
        let bitmap = self.record_bitmap()?;
        let byte = number / 8;
        if byte >= bitmap.size() {
            return Err(corrupt("a record beyond the MFT bitmap"));
        }
        let mut value = self.read_attr(&bitmap, byte, 1)?;
        if used {
            value[0] |= 1 << (number % 8);
        } else {
            value[0] &= !(1 << (number % 8));
        }
        match &bitmap.value {
            AttrValue::NonResident(_) => self.write_attr(&bitmap, byte, &value),
            AttrValue::Resident(data) => {
                let mut data = data.clone();
                data[byte as usize] = value[0];
                let mut image = self.image(MFT_RECORD)?;
                let mut attr = bitmap.clone();
                attr.value = AttrValue::Resident(data);
                image.set(attr);
                self.store(&image)
            }
        }
    }

    /// A free record, marked used (the MFT grown if it is full).
    fn allocate_record(&self, state: &mut WriteState) -> Result<u64, NtfsError> {
        for _ in 0..2 {
            let bitmap = self.record_bitmap()?;
            let records = self.records();
            let bytes = self.read_attr(&bitmap, 0, bitmap.size() as usize)?;
            let found = (FIRST_NEW_RECORD..records).find(|&n| bytes.get((n / 8) as usize).is_some_and(|b| b & (1 << (n % 8)) == 0));
            if let Some(number) = found {
                self.set_record_bit(number, true)?;
                return Ok(number);
            }
            self.grow_mft(state)?;
        }
        Err(NtfsError::Full)
    }

    /// Add records to the MFT: clusters for them, formatted, then claimed
    /// by $MFT's data (and its bitmap grown to cover them).
    fn grow_mft(&self, state: &mut WriteState) -> Result<(), NtfsError> {
        let mft = self.inode(MFT_RECORD)?;
        if mft.extended {
            return Err(NtfsError::Unsupported("growing an MFT with an attribute list".into()));
        }
        let cs = self.cluster_size as u64;
        let rs = self.record_size as u64;
        let (mut runs, size) = self.lock_mft().clone();
        let old_records = size / rs;
        let add_bytes = (MFT_GROWTH_RECORDS * rs).div_ceil(cs) * cs;
        let allocated: u64 = runs.iter().map(|r| r.len).sum::<u64>() * cs;
        // Room already allocated past the data is used first.
        let need_clusters = (size + add_bytes).saturating_sub(allocated).div_ceil(cs);
        let near = runs.last().and_then(|r| r.lcn.map(|l| l + r.len));
        let new_runs = self.allocate(state, need_clusters, near)?;
        let mut vcn = runs.last().map(|r| r.vcn + r.len).unwrap_or(0);
        for run in &new_runs {
            match runs.last_mut() {
                Some(last) if last.lcn.map(|l| l + last.len) == run.lcn => last.len += run.len,
                _ => runs.push(Run { vcn, lcn: run.lcn, len: run.len }),
            }
            vcn += run.len;
        }
        let new_size = size + add_bytes;
        let new_records = new_size / rs;
        // The new records, formatted (not in use).
        for number in old_records..new_records {
            let mut record = RecordImage::fresh(number, rs as usize, 1, 0).build(rs as usize)?;
            prepare_fixups(&mut record)?;
            self.write_runs(&runs, number * rs, &record)?;
        }
        // The bitmap, to cover them.
        let mut image = self.image(MFT_RECORD)?;
        let bitmap = image.get(ATTR_BITMAP, &[]).cloned().ok_or_else(|| corrupt("$MFT without its bitmap"))?;
        let bitmap_bytes = round8(new_records.div_ceil(8) as usize) as u64;
        let mut freed = Vec::new();
        if bitmap.size() < bitmap_bytes {
            let mut attr = bitmap.clone();
            match &bitmap.value {
                AttrValue::Resident(data) => {
                    let mut data = data.clone();
                    data.resize(bitmap_bytes as usize, 0);
                    attr.value = AttrValue::Resident(data);
                }
                AttrValue::NonResident(nr) => {
                    let mut nr = nr.clone();
                    if nr.allocated < bitmap_bytes {
                        let more = (bitmap_bytes - nr.allocated).div_ceil(cs);
                        let near = nr.runs.last().and_then(|r| r.lcn.map(|l| l + r.len));
                        let extra = self.allocate(state, more, near)?;
                        let mut vcn = nr.runs.last().map(|r| r.vcn + r.len).unwrap_or(0);
                        for run in &extra {
                            self.volume.write_at(run.lcn.unwrap() * cs, &vec![0u8; (run.len * cs) as usize])?;
                            nr.runs.push(Run { vcn, lcn: run.lcn, len: run.len });
                            vcn += run.len;
                        }
                        nr.allocated += more * cs;
                        nr.last_vcn = vcn - 1;
                        freed = extra;
                    }
                    // What was past the end reads as zeros.
                    let gap = bitmap_bytes - nr.initialized;
                    let at = nr.initialized;
                    nr.size = bitmap_bytes;
                    nr.initialized = bitmap_bytes;
                    self.write_runs(&nr.runs, at, &vec![0u8; gap as usize])?;
                    attr.value = AttrValue::NonResident(nr);
                }
            }
            image.set(attr);
        }
        let mut data = image.get(ATTR_DATA, &[]).cloned().ok_or_else(|| corrupt("$MFT without data"))?;
        let AttrValue::NonResident(nr) = &mut data.value else { return Err(corrupt("a resident MFT")) };
        nr.runs = runs.clone();
        nr.last_vcn = runs.last().map(|r| r.vcn + r.len - 1).unwrap_or(0);
        nr.allocated = nr.allocated.max((nr.last_vcn + 1) * cs);
        nr.size = new_size;
        nr.initialized = new_size;
        image.set(data);
        if !image.fits(rs as usize) {
            self.mark_clusters(&new_runs, false)?;
            self.mark_clusters(&freed, false)?;
            return Err(NtfsError::Full);
        }
        *self.lock_mft() = (runs, new_size);
        self.store(&image)
    }

    // ── Data ──

    /// Store `data` as a record's unnamed $DATA: in the record if it
    /// fits, in new clusters otherwise. Returns the runs it no longer uses.
    fn set_data(&self, state: &mut WriteState, image: &mut RecordImage, data: &[u8]) -> Result<Vec<Run>, NtfsError> {
        let old = image.get(ATTR_DATA, &[]).cloned();
        if old.as_ref().is_some_and(|a| a.flags & ATTR_FLAG_ENCRYPTED != 0) {
            return Err(NtfsError::Unsupported("writing an encrypted file".into()));
        }
        let old_runs = match old.as_ref().map(|a| &a.value) {
            Some(AttrValue::NonResident(nr)) => nr.runs.clone(),
            _ => Vec::new(),
        };
        let mut attr = old.unwrap_or(Attr { kind: ATTR_DATA, name: Vec::new(), flags: 0, instance: 0, value: AttrValue::Resident(Vec::new()), record: image.number });
        // Written plainly: no longer compressed or sparse.
        attr.flags &= !(ATTR_FLAG_COMPRESSED | ATTR_FLAG_SPARSE);
        attr.value = AttrValue::Resident(data.to_vec());
        if data.len() < self.record_size as usize {
            image.set(attr.clone());
            if image.fits(self.record_size as usize) {
                return Ok(old_runs);
            }
        }
        let cs = self.cluster_size as u64;
        let clusters = (data.len() as u64).div_ceil(cs);
        let runs = self.allocate(state, clusters, None)?;
        let mut padded = data.to_vec();
        padded.resize((clusters * cs) as usize, 0);
        if let Err(error) = self.write_runs(&runs, 0, &padded) {
            let _ = self.mark_clusters(&runs, false);
            return Err(error);
        }
        attr.value = AttrValue::NonResident(NonResident {
            first_vcn: 0,
            last_vcn: clusters - 1,
            runs: runs.clone(),
            allocated: clusters * cs,
            size: data.len() as u64,
            initialized: data.len() as u64,
            compression_unit: 0,
        });
        image.set(attr);
        if !image.fits(self.record_size as usize) {
            self.mark_clusters(&runs, false)?;
            return Err(NtfsError::Unsupported("free space too fragmented for the file's runs".into()));
        }
        Ok(old_runs)
    }

    /// The runs a record's attributes use.
    fn runs_of(image: &RecordImage) -> Vec<Run> {
        image
            .attrs
            .iter()
            .filter_map(|(a, _)| match &a.value {
                AttrValue::NonResident(nr) => Some(nr.runs.clone()),
                AttrValue::Resident(_) => None,
            })
            .flatten()
            .collect()
    }

    /// Times and attributes in $STANDARD_INFORMATION after a change.
    fn touch(&self, image: &mut RecordImage, data_changed: bool, clear: u32, set: u32) -> Result<(), NtfsError> {
        let Some(mut attr) = image.get(ATTR_STANDARD_INFORMATION, &[]).cloned() else { return Ok(()) };
        let Some(value) = attr.resident() else { return Ok(()) };
        let mut value = value.to_vec();
        if value.len() < 48 {
            return Ok(());
        }
        let now = self.now();
        if data_changed {
            put_u64(&mut value, 8, now);
        }
        put_u64(&mut value, 0x10, now);
        put_u64(&mut value, 0x18, now);
        let flags = (u32_at(&value, 0x20)? & !clear) | set;
        put_u32(&mut value, 0x20, flags);
        attr.value = AttrValue::Resident(value);
        image.set(attr);
        Ok(())
    }

    /// The times in a record's $STANDARD_INFORMATION (created, written,
    /// changed, accessed), which the directory's copies of its names take
    /// when they are written (as NTFS updates them from it).
    fn standard_times(image: &RecordImage) -> Option<[u64; 4]> {
        let value = image.get(ATTR_STANDARD_INFORMATION, &[]).and_then(Attr::resident)?;
        Some([u64_at(value, 0).ok()?, u64_at(value, 8).ok()?, u64_at(value, 0x10).ok()?, u64_at(value, 0x18).ok()?])
    }

    // ── Indexes ──

    /// Change a directory's index: entries removed (by file and name),
    /// others added, laid out again.
    pub(super) fn change_index(&self, state: &mut WriteState, dir: u64, remove: &[(u64, Vec<u16>)], add: Vec<IndexEntry>) -> Result<(), NtfsError> {
        let inode = self.inode(dir)?;
        if inode.extended {
            return Err(NtfsError::Unsupported("a directory with an attribute list".into()));
        }
        let mut entries = self.index_entries(&inode)?;
        entries.retain(|e| {
            let name = e.file_name().map(|n| n.name).unwrap_or_default();
            !remove.iter().any(|(r, n)| *r & REF_MASK == e.file_ref & REF_MASK && *n == name)
        });
        entries.extend(add);
        let upcase = self.upcase.clone();
        let mut keyed: Vec<(Vec<u16>, IndexEntry)> = entries.into_iter().map(|e| (e.file_name().map(|n| n.name).unwrap_or_default(), e)).collect();
        keyed.sort_by(|a, b| upcase.collate(&a.0, &b.0));
        for pair in keyed.windows(2) {
            if upcase.collate(&pair[0].0, &pair[1].0) == Ordering::Equal {
                // A name looked up first is never there twice.
                return Err(corrupt(&format!("{} twice in a directory", String::from_utf16_lossy(&pair[0].0))));
            }
        }
        let entries: Vec<IndexEntry> = keyed.into_iter().map(|(_, e)| e).collect();
        self.write_index(state, dir, entries)
    }

    /// Write a directory's index for these (sorted) entries.
    fn write_index(&self, state: &mut WriteState, dir: u64, entries: Vec<IndexEntry>) -> Result<(), NtfsError> {
        let rs = self.record_size as usize;
        let mut image = self.image(dir)?;
        let root_attr = image.get(ATTR_INDEX_ROOT, &i30()).cloned().ok_or_else(|| NtfsError::NotADirectory(format!("record {dir}")))?;
        let old_root = IndexRoot::parse(root_attr.resident().ok_or_else(|| corrupt("a non-resident index root"))?)?;
        let block_size = old_root.block_size as usize;
        let vcn_size = self.vcn_size(old_root.block_size);
        let vcns_per_block = block_size as u64 / vcn_size;
        // Small: everything in the root.
        let mut small = image.clone();
        let old_allocation = small.remove(ATTR_INDEX_ALLOCATION, &i30());
        let old_bitmap = small.remove(ATTR_BITMAP, &i30());
        let root_value = |node: Node| {
            let root = IndexRoot { node, ..old_root.clone() };
            let mut attr = root_attr.clone();
            attr.value = AttrValue::Resident(root.build());
            attr
        };
        small.set(root_value(Node { entries: entries.clone(), last_child: None }));
        if small.fits(rs) {
            let mut freed = Vec::new();
            for attr in [&old_allocation, &old_bitmap].into_iter().flatten() {
                if let AttrValue::NonResident(nr) = &attr.value {
                    freed.extend_from_slice(&nr.runs);
                }
            }
            self.store(&small)?;
            return self.mark_clusters(&freed, false);
        }
        // Large: the root points at one block; the tree is in blocks.
        let layout = index::layout(entries, 24, block_size, vcns_per_block)?;
        let needed = layout.blocks.len() as u64 * block_size as u64;
        let cs = self.cluster_size as u64;
        let mut allocation = match old_allocation.clone() {
            Some(attr) => attr,
            None => Attr {
                kind: ATTR_INDEX_ALLOCATION,
                name: i30(),
                flags: 0,
                instance: 0,
                value: AttrValue::NonResident(NonResident { first_vcn: 0, last_vcn: u64::MAX, runs: Vec::new(), allocated: 0, size: 0, initialized: 0, compression_unit: 0 }),
                record: dir,
            },
        };
        let AttrValue::NonResident(nr) = &mut allocation.value else { return Err(corrupt("a resident index allocation")) };
        if nr.compression_unit != 0 || nr.runs.iter().any(|r| r.lcn.is_none()) {
            return Err(NtfsError::Unsupported("a sparse or compressed index".into()));
        }
        let mut new_runs = Vec::new();
        if nr.allocated < needed {
            let more = (needed - nr.allocated).div_ceil(cs);
            let near = nr.runs.last().and_then(|r| r.lcn.map(|l| l + r.len));
            new_runs = self.allocate(state, more, near)?;
            let mut vcn = nr.runs.last().map(|r| r.vcn + r.len).unwrap_or(0);
            for run in &new_runs {
                match nr.runs.last_mut() {
                    Some(last) if last.lcn.map(|l| l + last.len) == run.lcn => last.len += run.len,
                    _ => nr.runs.push(Run { vcn, lcn: run.lcn, len: run.len }),
                }
                vcn += run.len;
            }
            nr.allocated += more * cs;
            nr.last_vcn = vcn - 1;
        }
        // Clusters past what the blocks need are given back.
        let keep = needed.div_ceil(cs);
        let mut freed_tail = Vec::new();
        if nr.allocated > keep * cs {
            let mut kept = Vec::new();
            for run in &nr.runs {
                if run.vcn >= keep {
                    freed_tail.push(*run);
                } else if run.vcn + run.len > keep {
                    let inside = keep - run.vcn;
                    kept.push(Run { len: inside, ..*run });
                    freed_tail.push(Run { vcn: keep, lcn: run.lcn.map(|l| l + inside), len: run.len - inside });
                } else {
                    kept.push(*run);
                }
            }
            nr.runs = kept;
            nr.allocated = keep * cs;
            nr.last_vcn = keep - 1;
        }
        let size = needed;
        let total_blocks = size / block_size as u64;
        nr.size = size;
        nr.initialized = size;
        let runs = nr.runs.clone();
        let mut bits = vec![0u8; round8(total_blocks.div_ceil(8) as usize).max(8)];
        for i in 0..layout.blocks.len() {
            bits[i / 8] |= 1 << (i % 8);
        }
        if old_bitmap.as_ref().is_some_and(|b| matches!(b.value, AttrValue::NonResident(_))) {
            self.mark_clusters(&new_runs, false)?;
            return Err(NtfsError::Unsupported("a non-resident index bitmap".into()));
        }
        let bitmap = Attr { kind: ATTR_BITMAP, name: i30(), flags: 0, instance: 0, value: AttrValue::Resident(bits), record: dir };
        image.set(root_value(layout.root));
        image.set(allocation);
        image.set(bitmap);
        if !image.fits(rs) {
            self.mark_clusters(&new_runs, false)?;
            return Err(NtfsError::Full);
        }
        // The blocks first, then the record that points at them.
        let mut blocks = Vec::with_capacity(layout.blocks.len() * block_size);
        for (i, node) in layout.blocks.iter().enumerate() {
            blocks.extend_from_slice(&index::build_block(block_size, i as u64 * vcns_per_block, node)?);
        }
        self.write_runs(&runs, 0, &blocks)?;
        self.store(&image)?;
        self.mark_clusters(&freed_tail, false)
    }

    /// Put a file's new key (sizes, times) in its directory's index entry
    /// in place.
    fn update_key(&self, dir: u64, file_ref: u64, name: &FileName) -> Result<(), NtfsError> {
        let inode = self.inode(dir)?;
        let (root, blocks) = self.directory_index(&inode)?;
        let key = name.build();
        let matches = |e: &IndexEntry| e.file_ref & REF_MASK == file_ref & REF_MASK && e.file_name().is_ok_and(|n| n.name == name.name);
        let mut node = root.node.clone();
        let mut at_vcn: Option<u64> = None;
        let mut seen = alloc::collections::BTreeSet::new();
        for _ in 0..=index::MAX_DEPTH {
            if let Some(i) = node.entries.iter().position(matches) {
                node.entries[i].key = key;
                return match at_vcn {
                    None => {
                        let mut image = self.image(dir)?;
                        let mut attr = image.get(ATTR_INDEX_ROOT, &i30()).cloned().ok_or_else(|| corrupt("index root gone"))?;
                        attr.value = AttrValue::Resident(IndexRoot { node, ..root }.build());
                        image.set(attr);
                        self.store(&image)
                    }
                    Some(vcn) => {
                        let block = index::build_block(blocks.block_size, vcn, &node)?;
                        let allocation = blocks.allocation.as_ref().ok_or_else(|| corrupt("index blocks gone"))?;
                        self.write_attr(allocation, vcn * blocks.vcn_size, &block)
                    }
                };
            }
            let mut next = node.last_child;
            for entry in &node.entries {
                if self.upcase.compare(&name.name, &entry.file_name()?.name) == Ordering::Less {
                    next = entry.child;
                    break;
                }
            }
            let Some(vcn) = next else { break };
            if !seen.insert(vcn) {
                return Err(corrupt("index block reached twice (a cycle)"));
            }
            node = index::Blocks::node(&blocks, vcn)?;
            at_vcn = Some(vcn);
        }
        Err(corrupt("a file missing from its directory's index"))
    }

    // ── Paths ──

    fn find_for_change(&self, path: &str) -> Result<Found, NtfsError> {
        let parts = normalize_path(path);
        let Some((_, parents)) = parts.split_last() else {
            return Err(NtfsError::InvalidName(path.to_string()));
        };
        let (parent, _) = self.resolve(&parents.join("/"))?;
        let (inode, name) = self.resolve(path)?;
        let name = name.ok_or_else(|| NtfsError::InvalidName(path.to_string()))?;
        if inode.number < FIRST_USER_RECORD {
            return Err(NtfsError::InvalidName(format!("{path} is part of the volume")));
        }
        if inode.extended {
            return Err(NtfsError::Unsupported(format!("{path} has an attribute list")));
        }
        Ok(Found { inode, name, parent })
    }

    /// The directory a new name goes in, and the name.
    fn place_for(&self, path: &str) -> Result<(Inode, String, Vec<u16>), NtfsError> {
        let parts = normalize_path(path);
        let Some((name, parents)) = parts.split_last() else {
            return Err(NtfsError::AlreadyExists(path.to_string()));
        };
        let units = valid_name(name)?;
        let (parent, _) = self.resolve(&parents.join("/"))?;
        if !parent.is_directory() {
            return Err(NtfsError::NotADirectory(parents.join("\\")));
        }
        let tag = parent.reparse_tag();
        if tag != 0 {
            return Err(NtfsError::ReparsePoint(parents.join("\\"), tag));
        }
        if parent.extended {
            return Err(NtfsError::Unsupported("a directory with an attribute list".into()));
        }
        Ok((parent, name.clone(), units))
    }

    /// The names a file has in `dir` that `found` stands for: it, and its
    /// DOS (or long) partner.
    fn names_in(&self, inode: &Inode, dir: u64, found: &FileName) -> Vec<FileName> {
        let names = inode.file_names();
        let in_dir: Vec<FileName> = names.into_iter().filter(|n| n.parent & REF_MASK == dir).collect();
        match found.namespace {
            NAMESPACE_WIN32 | NAMESPACE_DOS => in_dir.into_iter().filter(|n| n.name == found.name || n.namespace == NAMESPACE_DOS || n.namespace == NAMESPACE_WIN32).collect(),
            _ => in_dir.into_iter().filter(|n| n.name == found.name).collect(),
        }
    }

    /// Whether a name is taken in a directory (by a long or short name).
    fn name_taken(&self, dir: u64, name: &str) -> Result<bool, NtfsError> {
        let inode = self.inode(dir)?;
        let (root, blocks) = self.directory_index(&inode)?;
        let units: Vec<u16> = name.encode_utf16().collect();
        Ok(index::find(&root.node, &blocks, &self.upcase, &units)?.is_some())
    }

    /// The 8.3 name Windows would give a long name in `dir`: the name in
    /// capitals when that is 8.3 and free, else `BASE~N.EXT`.
    fn short_name(&self, dir: u64, name: &str) -> Result<String, NtfsError> {
        let upper = name.to_ascii_uppercase();
        if namespace_for(&upper) == NAMESPACE_WIN32_AND_DOS && !self.name_taken(dir, &upper)? {
            return Ok(upper);
        }
        let (base, ext) = dos_basis(name);
        for n in 1..10_000u32 {
            let tail = format!("~{n}");
            let keep: String = base.chars().take(8 - tail.len()).collect();
            let candidate = if ext.is_empty() { format!("{keep}{tail}") } else { format!("{keep}{tail}.{ext}") };
            if !self.name_taken(dir, &candidate)? {
                return Ok(candidate);
            }
        }
        Err(NtfsError::Full)
    }

    /// The names a new file gets in `parent`: one (an 8.3 name in
    /// capitals), or its long name and an 8.3 name beside it, as Windows
    /// makes them.
    fn new_names(&self, parent: &Inode, name: &str, units: Vec<u16>, directory: bool, times: [u64; 4], size: u64, allocated: u64, attributes: u32) -> Result<Vec<FileName>, NtfsError> {
        let long = self.new_file_name(parent, name, units, directory, times, size, allocated, attributes);
        if long.namespace == NAMESPACE_WIN32_AND_DOS {
            return Ok(vec![long]);
        }
        let short = self.short_name(parent.number, name)?;
        let dos = FileName { namespace: NAMESPACE_DOS, name: short.encode_utf16().collect(), ..long.clone() };
        Ok(vec![long, dos])
    }

    fn new_file_name(&self, parent: &Inode, name: &str, units: Vec<u16>, directory: bool, times: [u64; 4], size: u64, allocated: u64, attributes: u32) -> FileName {
        FileName {
            parent: parent.file_ref(),
            created: times[0],
            modified: times[1],
            changed: times[2],
            accessed: times[3],
            allocated,
            size,
            flags: if directory { FILE_NAME_INDEX_PRESENT | (attributes & !super::FILE_ATTRIBUTE_DIRECTORY) } else { attributes },
            reparse: 0,
            namespace: namespace_for(name),
            name: units,
        }
    }

    /// A new record for a file or directory in `parent`.
    fn make_record(&self, state: &mut WriteState, parent: &Inode, name: &str, units: Vec<u16>, directory: bool, data: &[u8]) -> Result<(RecordImage, Vec<FileName>, Vec<Run>), NtfsError> {
        let rs = self.record_size as usize;
        let now = self.now();
        let attributes = if directory { 0 } else { super::FILE_ATTRIBUTE_ARCHIVE };
        // The names first (their size does not change with the file's),
        // so the data is fitted beside them.
        let mut names = self.new_names(parent, name, units, directory, [now; 4], 0, 0, attributes)?;
        let number = self.allocate_record(state)?;
        let sequence = match self.read_record(number) {
            Ok(old) => match u16_at(&old, 0x10)?.wrapping_add(1) {
                0 => 1,
                n => n,
            },
            Err(_) => 1,
        };
        let flags = RECORD_IN_USE | if directory { RECORD_IS_DIRECTORY } else { 0 };
        let mut image = RecordImage::fresh(number, rs, sequence, flags);
        image.links = 1;
        let mut si = vec![0u8; 72];
        for at in [0, 8, 0x10, 0x18] {
            put_u64(&mut si, at, now);
        }
        put_u32(&mut si, 0x20, attributes);
        // The parent's security descriptor (by id in $Secure) is inherited.
        if let Some(parent_si) = parent.standard().filter(|v| v.len() >= 72) {
            put_u32(&mut si, 0x34, u32_at(parent_si, 0x34)?);
        }
        image.add(Attr { kind: ATTR_STANDARD_INFORMATION, name: Vec::new(), flags: 0, instance: 0, value: AttrValue::Resident(si), record: number });
        for file_name in &names {
            image.add(Attr { kind: ATTR_FILE_NAME, name: Vec::new(), flags: 0, instance: 0, value: AttrValue::Resident(file_name.build()), record: number });
        }
        if !image.fits(rs) {
            self.set_record_bit(number, false)?;
            return Err(NtfsError::InvalidName(format!("{name}: does not fit a record")));
        }
        let mut runs = Vec::new();
        if directory {
            let root = self.root()?.0;
            let (root_index, _) = self.directory_index(&root)?;
            let empty = IndexRoot { node: Node::default(), ..root_index };
            image.add(Attr { kind: ATTR_INDEX_ROOT, name: i30(), flags: 0, instance: 0, value: AttrValue::Resident(empty.build()), record: number });
        } else {
            runs = match self.set_data(state, &mut image, data) {
                Ok(_) => Self::runs_of(&image),
                Err(error) => {
                    self.set_record_bit(number, false)?;
                    return Err(error);
                }
            };
        }
        let (size, allocated) = image.get(ATTR_DATA, &[]).map(|a| (a.size(), a.allocated())).unwrap_or((0, 0));
        for file_name in &mut names {
            file_name.size = size;
            file_name.allocated = allocated;
        }
        let mut at = 0;
        for (attr, raw) in image.attrs.iter_mut().filter(|(a, _)| a.kind == ATTR_FILE_NAME) {
            attr.value = AttrValue::Resident(names[at].build());
            *raw = None;
            at += 1;
        }
        if !image.fits(rs) {
            self.mark_clusters(&runs, false)?;
            self.set_record_bit(number, false)?;
            return Err(NtfsError::InvalidName(format!("{name}: does not fit a record")));
        }
        Ok((image, names, runs))
    }

    /// Free a file: its clusters, its record.
    fn free_file(&self, inode: &Inode) -> Result<(), NtfsError> {
        let mut image = self.image(inode.number)?;
        let runs = Self::runs_of(&image);
        image.flags &= !RECORD_IN_USE;
        image.sequence = match image.sequence.wrapping_add(1) {
            0 => 1,
            n => n,
        };
        self.store(&image)?;
        self.set_record_bit(inode.number, false)?;
        self.mark_clusters(&runs, false)
    }

    // ── What programs do ──

    /// Make the file at `path` hold `data` (made, or replaced).
    pub fn write_file(&self, path: &str, data: &[u8]) -> Result<(), NtfsError> {
        self.change(|state| {
            let (parent, name, units) = self.place_for(path)?;
            match self.lookup(&parent, &name)? {
                Some((inode, found)) => {
                    if inode.is_directory() {
                        return Err(NtfsError::IsADirectory(path.to_string()));
                    }
                    if inode.number < FIRST_USER_RECORD {
                        return Err(NtfsError::InvalidName(format!("{path} is part of the volume")));
                    }
                    if inode.extended {
                        return Err(NtfsError::Unsupported(format!("{path} has an attribute list")));
                    }
                    let tag = inode.reparse_tag();
                    if tag != 0 {
                        return Err(NtfsError::ReparsePoint(path.to_string(), tag));
                    }
                    let mut image = self.image(inode.number)?;
                    let freed = self.set_data(state, &mut image, data)?;
                    let flags_clear = super::FILE_ATTRIBUTE_COMPRESSED | super::FILE_ATTRIBUTE_SPARSE_FILE;
                    self.touch(&mut image, true, flags_clear, super::FILE_ATTRIBUTE_ARCHIVE)?;
                    let (size, allocated) = image.get(ATTR_DATA, &[]).map(|a| (a.size(), a.allocated())).unwrap_or((0, 0));
                    let attributes = image.get(ATTR_STANDARD_INFORMATION, &[]).and_then(Attr::resident).and_then(|v| u32_at(v, 0x20).ok()).unwrap_or(super::FILE_ATTRIBUTE_ARCHIVE);
                    self.store(&image)?;
                    self.mark_clusters(&freed, false)?;
                    // The directory's copies of the names: sizes and times
                    // (a creation time set on it too, #753).
                    let now = self.now();
                    let times = Self::standard_times(&image);
                    for mut name in self.names_in(&inode, parent.number, &found) {
                        name.size = size;
                        name.allocated = allocated;
                        name.created = times.map_or(name.created, |t| t[0]);
                        name.modified = now;
                        name.changed = now;
                        name.accessed = now;
                        name.flags = (name.flags & FILE_NAME_INDEX_PRESENT) | attributes;
                        self.update_key(parent.number, inode.file_ref(), &name)?;
                    }
                    Ok(())
                }
                None => {
                    let (image, names, _) = self.make_record(state, &parent, &name, units, false, data)?;
                    let file_ref = image.number | (image.sequence as u64) << 48;
                    self.store(&image)?;
                    let entries = names.iter().map(|n| IndexEntry { file_ref, key: n.build(), child: None }).collect();
                    if let Err(error) = self.change_index(state, parent.number, &[], entries) {
                        if is_refusal(&error) {
                            self.free_file(&self.inode(image.number)?)?;
                        }
                        return Err(error);
                    }
                    Ok(())
                }
            }
        })
    }

    /// Make a directory at `path` (its parent must be there).
    pub fn create_dir(&self, path: &str) -> Result<(), NtfsError> {
        self.change(|state| {
            let (parent, name, units) = self.place_for(path)?;
            if self.lookup(&parent, &name)?.is_some() {
                return Err(NtfsError::AlreadyExists(path.to_string()));
            }
            let (image, names, _) = self.make_record(state, &parent, &name, units, true, &[])?;
            let file_ref = image.number | (image.sequence as u64) << 48;
            self.store(&image)?;
            let entries = names.iter().map(|n| IndexEntry { file_ref, key: n.build(), child: None }).collect();
            if let Err(error) = self.change_index(state, parent.number, &[], entries) {
                if is_refusal(&error) {
                    self.free_file(&self.inode(image.number)?)?;
                }
                return Err(error);
            }
            Ok(())
        })
    }

    /// Remove the file or empty directory at `path` (a file with other
    /// hard links keeps them).
    pub fn remove(&self, path: &str) -> Result<(), NtfsError> {
        self.change(|state| self.remove_found(state, self.find_for_change(path)?, path))
    }

    fn remove_found(&self, state: &mut WriteState, found: Found, path: &str) -> Result<(), NtfsError> {
        let Found { inode, name, parent } = found;
        if inode.is_directory() && !self.index_entries(&inode)?.is_empty() {
            return Err(NtfsError::DirectoryNotEmpty(path.to_string()));
        }
        let names = self.names_in(&inode, parent.number, &name);
        let remove: Vec<(u64, Vec<u16>)> = names.iter().map(|n| (inode.number, n.name.clone())).collect();
        self.change_index(state, parent.number, &remove, Vec::new())?;
        let all = inode.file_names();
        let left = all.len() - all.iter().filter(|n| names.contains(n)).count();
        if left > 0 {
            // Other hard links stay: only these names go.
            let mut image = self.image(inode.number)?;
            image.attrs.retain(|(a, _)| !(a.kind == ATTR_FILE_NAME && a.resident().and_then(|v| FileName::parse(v).ok()).is_some_and(|n| names.contains(&n))));
            let links = image.attrs.iter().filter(|(a, _)| a.kind == ATTR_FILE_NAME).filter(|(a, _)| a.resident().and_then(|v| FileName::parse(v).ok()).is_some_and(|n| n.namespace != NAMESPACE_DOS)).count();
            image.links = links as u16;
            self.touch(&mut image, false, 0, 0)?;
            return self.store(&image);
        }
        self.free_file(&inode)
    }

    /// Set the read-only, hidden, system and archive attributes of the
    /// file or directory at `path` (`SETTABLE_ATTRIBUTES` of
    /// `attributes`; its others stay) in its $STANDARD_INFORMATION and
    /// its names' copies in the directory, as SetFileAttributes does.
    pub fn set_attributes(&self, path: &str, attributes: u32) -> Result<(), NtfsError> {
        use super::SETTABLE_ATTRIBUTES;
        if normalize_path(path).is_empty() {
            return Ok(());
        }
        self.change(|_| {
            let found = self.find_for_change(path)?;
            let mut image = self.image(found.inode.number)?;
            self.touch(&mut image, false, SETTABLE_ATTRIBUTES, attributes & SETTABLE_ATTRIBUTES)?;
            let flags = image.get(ATTR_STANDARD_INFORMATION, &[]).and_then(Attr::resident).and_then(|v| u32_at(v, 0x20).ok()).unwrap_or(0);
            self.store(&image)?;
            for mut name in self.names_in(&found.inode, found.parent.number, &found.name) {
                name.flags = (name.flags & (FILE_NAME_INDEX_PRESENT | super::FILE_ATTRIBUTE_DIRECTORY)) | (flags & !super::FILE_ATTRIBUTE_DIRECTORY);
                self.update_key(found.parent.number, found.inode.file_ref(), &name)?;
            }
            Ok(())
        })
    }

    /// Set the creation, last write and last access times (NTFS times,
    /// 100 ns since 1601; None leaves one) of the file or directory at
    /// `path`, as SetFileTime does: in its $STANDARD_INFORMATION, with
    /// the change time now, and in its names' copies in the directory's
    /// index, which directory listings read. (The $FILE_NAME attributes
    /// in its own record keep the times it was named at, as Windows
    /// leaves them.)
    pub fn set_times(&self, path: &str, created: Option<u64>, written: Option<u64>, accessed: Option<u64>) -> Result<(), NtfsError> {
        if normalize_path(path).is_empty() {
            return Ok(());
        }
        self.change(|_| {
            let found = self.find_for_change(path)?;
            let mut image = self.image(found.inode.number)?;
            let mut attr = image.get(ATTR_STANDARD_INFORMATION, &[]).cloned().ok_or_else(|| corrupt("no $STANDARD_INFORMATION"))?;
            let mut value = attr.resident().ok_or_else(|| corrupt("$STANDARD_INFORMATION not resident"))?.to_vec();
            if value.len() < 0x20 {
                return Err(corrupt("$STANDARD_INFORMATION too short"));
            }
            let now = self.now();
            for (at, time) in [(0, created), (8, written), (0x18, accessed)] {
                if let Some(time) = time {
                    put_u64(&mut value, at, time);
                }
            }
            put_u64(&mut value, 0x10, now);
            let times = [u64_at(&value, 0)?, u64_at(&value, 8)?, now, u64_at(&value, 0x18)?];
            attr.value = AttrValue::Resident(value);
            image.set(attr);
            self.store(&image)?;
            for mut name in self.names_in(&found.inode, found.parent.number, &found.name) {
                [name.created, name.modified, name.changed, name.accessed] = times;
                self.update_key(found.parent.number, found.inode.file_ref(), &name)?;
            }
            Ok(())
        })
    }

    /// Give the file at `from` another name, `to` (a hard link, #1657):
    /// one $FILE_NAME of the POSIX namespace (no 8.3 name beside it) in
    /// `to`'s directory, the file's times, size and attributes in it. A
    /// directory gets none (IsADirectory); a name taken is AlreadyExists.
    pub fn hard_link(&self, from: &str, to: &str) -> Result<(), NtfsError> {
        self.change(|state| {
            let source = self.find_for_change(from)?;
            if source.inode.is_directory() {
                return Err(NtfsError::IsADirectory(from.to_string()));
            }
            let (target_dir, name, units) = self.place_for(to)?;
            if self.lookup(&target_dir, &name)?.is_some() {
                return Err(NtfsError::AlreadyExists(to.to_string()));
            }
            let template = source.name.clone();
            let mut image = self.image(source.inode.number)?;
            let (size, allocated) = image.get(ATTR_DATA, &[]).map(|a| (a.size(), a.allocated())).unwrap_or((template.size, template.allocated));
            let times = match Self::standard_times(&image) {
                Some([created, modified, _, accessed]) => [created, modified, self.now(), accessed],
                None => [template.created, template.modified, self.now(), template.accessed],
            };
            let link = FileName {
                parent: target_dir.file_ref(),
                created: times[0],
                modified: times[1],
                changed: times[2],
                accessed: times[3],
                allocated,
                size,
                flags: template.flags & !FILE_NAME_INDEX_PRESENT,
                reparse: template.reparse,
                namespace: NAMESPACE_POSIX,
                name: units,
            };
            image.add(Attr { kind: ATTR_FILE_NAME, name: Vec::new(), flags: 0, instance: 0, value: AttrValue::Resident(link.build()), record: image.number });
            // (A long name and its 8.3 partner are one link.)
            let links = image.attrs.iter().filter(|(a, _)| a.kind == ATTR_FILE_NAME).filter(|(a, _)| a.resident().and_then(|v| FileName::parse(v).ok()).is_some_and(|n| n.namespace != NAMESPACE_DOS)).count();
            image.links = links as u16;
            self.touch(&mut image, false, 0, 0)?;
            if !image.fits(self.record_size as usize) {
                return Err(NtfsError::InvalidName(to.to_string()));
            }
            self.store(&image)?;
            self.change_index(state, target_dir.number, &[], vec![IndexEntry { file_ref: source.inode.file_ref(), key: link.build(), child: None }])
        })
    }

    /// Move or rename `from` to `to`, replacing a file there.
    pub fn rename(&self, from: &str, to: &str) -> Result<(), NtfsError> {
        self.change(|state| {
            let source = self.find_for_change(from)?;
            let (target_dir, name, units) = self.place_for(to)?;
            // A directory into itself.
            if source.inode.is_directory() {
                let mut at = target_dir.clone();
                for _ in 0..1024 {
                    if at.number == source.inode.number {
                        return Err(NtfsError::InvalidName(to.to_string()));
                    }
                    if at.number == super::ROOT_RECORD {
                        break;
                    }
                    let parent = at.file_names().first().map(|n| n.parent & REF_MASK).ok_or_else(|| corrupt("a directory without a name"))?;
                    at = self.inode(parent)?;
                }
            }
            if let Some((existing, existing_name)) = self.lookup(&target_dir, &name)? {
                if existing.number != source.inode.number {
                    if existing.is_directory() || source.inode.is_directory() {
                        return Err(NtfsError::AlreadyExists(to.to_string()));
                    }
                    if existing.number < FIRST_USER_RECORD || existing.extended {
                        return Err(NtfsError::AlreadyExists(to.to_string()));
                    }
                    self.remove_found(state, Found { inode: existing, name: existing_name, parent: target_dir.clone() }, to)?;
                }
            }
            let old_names = self.names_in(&source.inode, source.parent.number, &source.name);
            let mut image = self.image(source.inode.number)?;
            image.attrs.retain(|(a, _)| !(a.kind == ATTR_FILE_NAME && a.resident().and_then(|v| FileName::parse(v).ok()).is_some_and(|n| old_names.contains(&n))));
            let template = old_names.first().cloned().ok_or_else(|| corrupt("a file without its name"))?;
            let target_dir = self.inode(target_dir.number)?;
            let (size, allocated) = image.get(ATTR_DATA, &[]).map(|a| (a.size(), a.allocated())).unwrap_or((template.size, template.allocated));
            // (The new names take the file's times, as NTFS gives them.)
            let times = match Self::standard_times(&image) {
                Some([created, modified, _, accessed]) => [created, modified, self.now(), accessed],
                None => [template.created, template.modified, self.now(), template.accessed],
            };
            let mut new_names = self.new_names(&target_dir, &name, units, source.inode.is_directory(), times, size, allocated, template.flags & !FILE_NAME_INDEX_PRESENT)?;
            for new_name in &mut new_names {
                new_name.reparse = template.reparse;
                image.add(Attr { kind: ATTR_FILE_NAME, name: Vec::new(), flags: 0, instance: 0, value: AttrValue::Resident(new_name.build()), record: image.number });
            }
            self.touch(&mut image, false, 0, 0)?;
            if !image.fits(self.record_size as usize) {
                return Err(NtfsError::InvalidName(to.to_string()));
            }
            let file_ref = source.inode.file_ref();
            let remove: Vec<(u64, Vec<u16>)> = old_names.iter().map(|n| (source.inode.number, n.name.clone())).collect();
            let entries: Vec<IndexEntry> = new_names.iter().map(|n| IndexEntry { file_ref, key: n.build(), child: None }).collect();
            self.store(&image)?;
            if target_dir.number == source.parent.number {
                self.change_index(state, target_dir.number, &remove, entries)
            } else {
                self.change_index(state, target_dir.number, &[], entries)?;
                self.change_index(state, source.parent.number, &remove, Vec::new())
            }
        })
    }
}
