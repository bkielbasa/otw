//! The on-disk structures below files: multi-sector fixups, MFT record
//! headers, attributes, and data runs. Everything here treats its input as
//! untrusted: every offset and length is checked before it is used.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{string::String, vec::Vec};

use super::NtfsError;

/// The stride of the update sequence: fixups protect each 512 bytes.
pub(super) const FIXUP_STRIDE: usize = 512;

pub(super) const ATTR_STANDARD_INFORMATION: u32 = 0x10;
pub(super) const ATTR_ATTRIBUTE_LIST: u32 = 0x20;
pub(super) const ATTR_FILE_NAME: u32 = 0x30;
pub(super) const ATTR_VOLUME_NAME: u32 = 0x60;
pub(super) const ATTR_VOLUME_INFORMATION: u32 = 0x70;
pub(super) const ATTR_DATA: u32 = 0x80;
pub(super) const ATTR_INDEX_ROOT: u32 = 0x90;
pub(super) const ATTR_INDEX_ALLOCATION: u32 = 0xa0;
pub(super) const ATTR_BITMAP: u32 = 0xb0;
pub(super) const ATTR_REPARSE_POINT: u32 = 0xc0;
pub(super) const ATTR_END: u32 = 0xffff_ffff;

/// Record header flags.
pub(super) const RECORD_IN_USE: u16 = 0x0001;
pub(super) const RECORD_IS_DIRECTORY: u16 = 0x0002;

/// Attribute flags.
pub(super) const ATTR_FLAG_COMPRESSED: u16 = 0x0001;
pub(super) const ATTR_FLAG_ENCRYPTED: u16 = 0x4000;
pub(super) const ATTR_FLAG_SPARSE: u16 = 0x8000;

pub(super) fn corrupt(what: &str) -> NtfsError {
    NtfsError::Corrupt(what.into())
}

pub(super) fn u8_at(bytes: &[u8], offset: usize) -> Result<u8, NtfsError> {
    bytes.get(offset).copied().ok_or_else(|| corrupt("structure cut short"))
}

pub(super) fn u16_at(bytes: &[u8], offset: usize) -> Result<u16, NtfsError> {
    let b = bytes.get(offset..offset.checked_add(2).ok_or_else(|| corrupt("offset overflow"))?).ok_or_else(|| corrupt("structure cut short"))?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}

pub(super) fn u32_at(bytes: &[u8], offset: usize) -> Result<u32, NtfsError> {
    let b = bytes.get(offset..offset.checked_add(4).ok_or_else(|| corrupt("offset overflow"))?).ok_or_else(|| corrupt("structure cut short"))?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

pub(super) fn u64_at(bytes: &[u8], offset: usize) -> Result<u64, NtfsError> {
    let b = bytes.get(offset..offset.checked_add(8).ok_or_else(|| corrupt("offset overflow"))?).ok_or_else(|| corrupt("structure cut short"))?;
    Ok(u64::from_le_bytes(b.try_into().unwrap()))
}

pub(super) fn put_u16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

pub(super) fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

pub(super) fn put_u64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

/// UTF-16 units at `offset`, `count` of them.
pub(super) fn utf16_at(bytes: &[u8], offset: usize, count: usize) -> Result<Vec<u16>, NtfsError> {
    let end = count.checked_mul(2).and_then(|n| n.checked_add(offset)).ok_or_else(|| corrupt("name overflow"))?;
    let raw = bytes.get(offset..end).ok_or_else(|| corrupt("name outside its structure"))?;
    Ok(raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect())
}

pub(super) fn round8(n: usize) -> usize {
    (n + 7) & !7
}

/// Undo the update sequence of a multi-sector structure (an MFT record,
/// an index block) read from disk: each 512-byte stride ends with the
/// sequence number, and the bytes it replaced are kept in the array.
/// A stride whose end does not match was torn by an interrupted write.
pub(super) fn apply_fixups(buffer: &mut [u8], magic: &[u8; 4]) -> Result<(), NtfsError> {
    if buffer.len() < 8 || &buffer[0..4] != magic {
        return Err(corrupt(if magic == b"FILE" { "MFT record without its FILE signature" } else { "index block without its INDX signature" }));
    }
    let usa_offset = u16_at(buffer, 4)? as usize;
    let usa_count = u16_at(buffer, 6)? as usize;
    if usa_count < 2 || (usa_count - 1) * FIXUP_STRIDE != buffer.len() || usa_offset % 2 != 0 || usa_offset < 8 {
        return Err(corrupt("bad update sequence array"));
    }
    if usa_offset + usa_count * 2 > FIXUP_STRIDE - 2 {
        return Err(corrupt("update sequence array outside the first sector"));
    }
    let usn = [buffer[usa_offset], buffer[usa_offset + 1]];
    for i in 1..usa_count {
        let end = i * FIXUP_STRIDE - 2;
        if buffer[end..end + 2] != usn {
            return Err(corrupt("torn multi-sector write (fixup mismatch)"));
        }
        let saved = usa_offset + i * 2;
        buffer[end] = buffer[saved];
        buffer[end + 1] = buffer[saved + 1];
    }
    Ok(())
}

/// Protect a structure before it is written: a new sequence number at the
/// end of every stride, the bytes it covers kept in the array.
pub(super) fn prepare_fixups(buffer: &mut [u8]) -> Result<(), NtfsError> {
    let usa_offset = u16_at(buffer, 4)? as usize;
    let usa_count = u16_at(buffer, 6)? as usize;
    if usa_count < 2 || (usa_count - 1) * FIXUP_STRIDE != buffer.len() || usa_offset + usa_count * 2 > FIXUP_STRIDE - 2 {
        return Err(corrupt("bad update sequence array"));
    }
    let mut usn = u16_at(buffer, usa_offset)?.wrapping_add(1);
    if usn == 0 || usn == 0xffff {
        usn = 1;
    }
    put_u16(buffer, usa_offset, usn);
    for i in 1..usa_count {
        let end = i * FIXUP_STRIDE - 2;
        let saved = usa_offset + i * 2;
        buffer[saved] = buffer[end];
        buffer[saved + 1] = buffer[end + 1];
        put_u16(buffer, end, usn);
    }
    Ok(())
}

/// A run of clusters: `len` clusters from `vcn` in the stream at `lcn` on
/// the volume, or not stored at all (sparse, `lcn` None: reads as zeros).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub vcn: u64,
    pub lcn: Option<u64>,
    pub len: u64,
}

/// Decode mapping pairs starting at `first_vcn`. Each run must lie in
/// the volume's `total_clusters`.
pub(super) fn decode_runs(bytes: &[u8], first_vcn: u64, total_clusters: u64) -> Result<Vec<Run>, NtfsError> {
    let mut runs = Vec::new();
    let mut pos = 0usize;
    let mut vcn = first_vcn;
    let mut lcn: i64 = 0;
    loop {
        let header = *bytes.get(pos).ok_or_else(|| corrupt("data runs without an end"))?;
        if header == 0 {
            return Ok(runs);
        }
        let len_bytes = (header & 0x0f) as usize;
        let off_bytes = (header >> 4) as usize;
        if len_bytes == 0 || len_bytes > 8 || off_bytes > 8 {
            return Err(corrupt("bad data run header"));
        }
        let field = bytes.get(pos + 1..pos + 1 + len_bytes + off_bytes).ok_or_else(|| corrupt("data run cut short"))?;
        let mut len = 0u64;
        for (i, &b) in field[..len_bytes].iter().enumerate() {
            len |= (b as u64) << (8 * i);
        }
        if len == 0 || len > i64::MAX as u64 {
            return Err(corrupt("data run of no clusters"));
        }
        let run_lcn = if off_bytes == 0 {
            None
        } else {
            let raw = &field[len_bytes..];
            let mut delta = 0i64;
            for (i, &b) in raw.iter().enumerate() {
                delta |= (b as i64) << (8 * i);
            }
            // Sign-extend from the top byte.
            if off_bytes < 8 && raw[off_bytes - 1] & 0x80 != 0 {
                delta |= -1i64 << (8 * off_bytes);
            }
            lcn = lcn.checked_add(delta).ok_or_else(|| corrupt("data run offset overflow"))?;
            if lcn < 0 {
                return Err(corrupt("data run before the volume"));
            }
            let end = (lcn as u64).checked_add(len).ok_or_else(|| corrupt("data run overflow"))?;
            if end > total_clusters {
                return Err(corrupt("data run beyond the volume"));
            }
            Some(lcn as u64)
        };
        runs.push(Run { vcn, lcn: run_lcn, len });
        vcn = vcn.checked_add(len).ok_or_else(|| corrupt("data run overflow"))?;
        pos += 1 + len_bytes + off_bytes;
    }
}

fn signed_bytes(value: i64) -> usize {
    (1..=8).find(|&n| {
        let shift = 64 - 8 * n as u32;
        n == 8 || (value << shift) >> shift == value
    }).unwrap_or(8)
}

fn unsigned_bytes(value: u64) -> usize {
    (1..=8).find(|&n| n == 8 || value >> (8 * n) == 0).unwrap_or(8)
}

/// Encode runs as mapping pairs (with the terminating zero).
pub(super) fn encode_runs(runs: &[Run]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut last_lcn: i64 = 0;
    for run in runs {
        let len_bytes = unsigned_bytes(run.len);
        match run.lcn {
            None => {
                out.push(len_bytes as u8);
                out.extend_from_slice(&run.len.to_le_bytes()[..len_bytes]);
            }
            Some(lcn) => {
                let delta = lcn as i64 - last_lcn;
                let off_bytes = signed_bytes(delta);
                out.push((len_bytes | off_bytes << 4) as u8);
                out.extend_from_slice(&run.len.to_le_bytes()[..len_bytes]);
                out.extend_from_slice(&delta.to_le_bytes()[..off_bytes]);
                last_lcn = lcn as i64;
            }
        }
    }
    out.push(0);
    out
}

/// A record's header.
#[derive(Clone, Debug)]
pub(super) struct RecordHeader {
    pub sequence: u16,
    pub links: u16,
    pub attrs_offset: usize,
    pub flags: u16,
    pub bytes_in_use: usize,
    /// The base record of an extension record (0: this is a base record).
    pub base: u64,
    pub next_instance: u16,
}

pub(super) fn record_header(record: &[u8]) -> Result<RecordHeader, NtfsError> {
    let attrs_offset = u16_at(record, 0x14)? as usize;
    let bytes_in_use = u32_at(record, 0x18)? as usize;
    if bytes_in_use > record.len() || attrs_offset < 0x2a || attrs_offset % 8 != 0 || attrs_offset + 8 > bytes_in_use {
        return Err(corrupt("MFT record header out of bounds"));
    }
    Ok(RecordHeader {
        sequence: u16_at(record, 0x10)?,
        links: u16_at(record, 0x12)?,
        attrs_offset,
        flags: u16_at(record, 0x16)?,
        bytes_in_use,
        base: u64_at(record, 0x20)? & super::REF_MASK,
        next_instance: u16_at(record, 0x28)?,
    })
}

/// A non-resident attribute's description and runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NonResident {
    pub first_vcn: u64,
    pub last_vcn: u64,
    pub runs: Vec<Run>,
    pub allocated: u64,
    pub size: u64,
    pub initialized: u64,
    /// log2 of the clusters in a compression unit (0: not compressed).
    pub compression_unit: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttrValue {
    Resident(Vec<u8>),
    NonResident(NonResident),
}

/// One attribute as found in a record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attr {
    pub kind: u32,
    pub name: Vec<u16>,
    pub flags: u16,
    pub instance: u16,
    pub value: AttrValue,
    /// The record it is in.
    pub record: u64,
}

impl Attr {
    pub fn named(&self, name: &[u16]) -> bool {
        self.name == name
    }

    pub fn resident(&self) -> Option<&[u8]> {
        match &self.value {
            AttrValue::Resident(data) => Some(data),
            AttrValue::NonResident(_) => None,
        }
    }

    /// The stream's length in bytes.
    pub fn size(&self) -> u64 {
        match &self.value {
            AttrValue::Resident(data) => data.len() as u64,
            AttrValue::NonResident(nr) => nr.size,
        }
    }

    pub fn allocated(&self) -> u64 {
        match &self.value {
            AttrValue::Resident(data) => round8(data.len()) as u64,
            AttrValue::NonResident(nr) => nr.allocated,
        }
    }
}

/// The raw attributes of a record: (offset, length) of each, in order.
pub(super) fn attribute_spans(record: &[u8], header: &RecordHeader) -> Result<Vec<(usize, usize)>, NtfsError> {
    let mut spans = Vec::new();
    let mut offset = header.attrs_offset;
    loop {
        let kind = u32_at(record, offset)?;
        if kind == ATTR_END {
            return Ok(spans);
        }
        let length = u32_at(record, offset + 4)? as usize;
        if length < 24 || length % 8 != 0 || offset + length > header.bytes_in_use {
            return Err(corrupt("attribute out of its record"));
        }
        spans.push((offset, length));
        offset += length;
        // Each attribute takes at least 24 bytes, so this ends.
    }
}

/// Parse one attribute (the bytes of its span).
pub(super) fn parse_attribute(raw: &[u8], record: u64, total_clusters: u64) -> Result<Attr, NtfsError> {
    let kind = u32_at(raw, 0)?;
    let non_resident = u8_at(raw, 8)?;
    let name_len = u8_at(raw, 9)? as usize;
    let name_offset = u16_at(raw, 10)? as usize;
    let flags = u16_at(raw, 12)?;
    let instance = u16_at(raw, 14)?;
    let name = if name_len == 0 { Vec::new() } else { utf16_at(raw, name_offset, name_len)? };
    let value = match non_resident {
        0 => {
            let value_len = u32_at(raw, 16)? as usize;
            let value_offset = u16_at(raw, 20)? as usize;
            let end = value_offset.checked_add(value_len).ok_or_else(|| corrupt("resident value overflow"))?;
            let data = raw.get(value_offset..end).ok_or_else(|| corrupt("resident value outside its attribute"))?;
            AttrValue::Resident(data.to_vec())
        }
        1 => {
            if raw.len() < 0x40 {
                return Err(corrupt("non-resident attribute header cut short"));
            }
            let first_vcn = u64_at(raw, 0x10)?;
            let last_vcn = u64_at(raw, 0x18)?;
            let pairs_offset = u16_at(raw, 0x20)? as usize;
            let compression_unit = u8_at(raw, 0x22)?;
            let allocated = u64_at(raw, 0x28)?;
            let size = u64_at(raw, 0x30)?;
            let initialized = u64_at(raw, 0x38)?;
            if pairs_offset < 0x40 || pairs_offset >= raw.len() {
                return Err(corrupt("data runs outside their attribute"));
            }
            if compression_unit > 16 {
                return Err(corrupt("bad compression unit"));
            }
            let runs = decode_runs(&raw[pairs_offset..], first_vcn, total_clusters)?;
            AttrValue::NonResident(NonResident { first_vcn, last_vcn, runs, allocated, size, initialized, compression_unit })
        }
        _ => return Err(corrupt("attribute neither resident nor non-resident")),
    };
    Ok(Attr { kind, name, flags, instance, value, record })
}

/// Every attribute of a record.
pub(super) fn parse_attributes(record: &[u8], number: u64, total_clusters: u64) -> Result<(RecordHeader, Vec<Attr>), NtfsError> {
    let header = record_header(record)?;
    let mut attrs = Vec::new();
    for (offset, length) in attribute_spans(record, &header)? {
        attrs.push(parse_attribute(&record[offset..offset + length], number, total_clusters)?);
    }
    Ok((header, attrs))
}

/// Serialize an attribute (with the given instance number).
pub(super) fn build_attribute(attr: &Attr) -> Vec<u8> {
    let name_bytes: Vec<u8> = attr.name.iter().flat_map(|u| u.to_le_bytes()).collect();
    match &attr.value {
        AttrValue::Resident(data) => {
            let name_offset = 0x18;
            let value_offset = round8(name_offset + name_bytes.len());
            let length = round8(value_offset + data.len());
            let mut out = vec![0u8; length];
            put_u32(&mut out, 0, attr.kind);
            put_u32(&mut out, 4, length as u32);
            out[8] = 0;
            out[9] = attr.name.len() as u8;
            put_u16(&mut out, 10, name_offset as u16);
            put_u16(&mut out, 12, attr.flags);
            put_u16(&mut out, 14, attr.instance);
            put_u32(&mut out, 16, data.len() as u32);
            put_u16(&mut out, 20, value_offset as u16);
            // A file name is indexed (in its directory).
            out[22] = u8::from(attr.kind == ATTR_FILE_NAME);
            out[name_offset..name_offset + name_bytes.len()].copy_from_slice(&name_bytes);
            out[value_offset..value_offset + data.len()].copy_from_slice(data);
            out
        }
        AttrValue::NonResident(nr) => {
            let compressed = nr.compression_unit != 0;
            let name_offset = if compressed { 0x48 } else { 0x40 };
            let pairs_offset = round8(name_offset + name_bytes.len());
            let pairs = encode_runs(&nr.runs);
            let length = round8(pairs_offset + pairs.len());
            let mut out = vec![0u8; length];
            put_u32(&mut out, 0, attr.kind);
            put_u32(&mut out, 4, length as u32);
            out[8] = 1;
            out[9] = attr.name.len() as u8;
            put_u16(&mut out, 10, name_offset as u16);
            put_u16(&mut out, 12, attr.flags);
            put_u16(&mut out, 14, attr.instance);
            put_u64(&mut out, 0x10, nr.first_vcn);
            put_u64(&mut out, 0x18, nr.last_vcn);
            put_u16(&mut out, 0x20, pairs_offset as u16);
            out[0x22] = nr.compression_unit;
            put_u64(&mut out, 0x28, nr.allocated);
            put_u64(&mut out, 0x30, nr.size);
            put_u64(&mut out, 0x38, nr.initialized);
            if compressed {
                put_u64(&mut out, 0x40, nr.allocated);
            }
            out[name_offset..name_offset + name_bytes.len()].copy_from_slice(&name_bytes);
            out[pairs_offset..pairs_offset + pairs.len()].copy_from_slice(&pairs);
            out
        }
    }
}

/// A file name attribute's value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileName {
    pub parent: u64,
    pub created: u64,
    pub modified: u64,
    pub changed: u64,
    pub accessed: u64,
    pub allocated: u64,
    pub size: u64,
    pub flags: u32,
    pub reparse: u32,
    pub namespace: u8,
    pub name: Vec<u16>,
}

#[cfg(test)]
pub(super) const NAMESPACE_POSIX: u8 = 0;
pub(super) const NAMESPACE_WIN32: u8 = 1;
pub(super) const NAMESPACE_DOS: u8 = 2;
pub(super) const NAMESPACE_WIN32_AND_DOS: u8 = 3;

/// The flag a file name's flags carry for a directory.
pub(super) const FILE_NAME_INDEX_PRESENT: u32 = 0x1000_0000;

impl FileName {
    pub fn parse(bytes: &[u8]) -> Result<Self, NtfsError> {
        let name_len = u8_at(bytes, 0x40)? as usize;
        let namespace = u8_at(bytes, 0x41)?;
        if namespace > 3 {
            return Err(corrupt("bad file name namespace"));
        }
        Ok(Self {
            parent: u64_at(bytes, 0)?,
            created: u64_at(bytes, 8)?,
            modified: u64_at(bytes, 0x10)?,
            changed: u64_at(bytes, 0x18)?,
            accessed: u64_at(bytes, 0x20)?,
            allocated: u64_at(bytes, 0x28)?,
            size: u64_at(bytes, 0x30)?,
            flags: u32_at(bytes, 0x38)?,
            reparse: u32_at(bytes, 0x3c)?,
            namespace,
            name: utf16_at(bytes, 0x42, name_len)?,
        })
    }

    pub fn build(&self) -> Vec<u8> {
        let mut out = vec![0u8; 0x42 + self.name.len() * 2];
        put_u64(&mut out, 0, self.parent);
        put_u64(&mut out, 8, self.created);
        put_u64(&mut out, 0x10, self.modified);
        put_u64(&mut out, 0x18, self.changed);
        put_u64(&mut out, 0x20, self.accessed);
        put_u64(&mut out, 0x28, self.allocated);
        put_u64(&mut out, 0x30, self.size);
        put_u32(&mut out, 0x38, self.flags);
        put_u32(&mut out, 0x3c, self.reparse);
        out[0x40] = self.name.len() as u8;
        out[0x41] = self.namespace;
        for (i, unit) in self.name.iter().enumerate() {
            put_u16(&mut out, 0x42 + i * 2, *unit);
        }
        out
    }

    pub fn name_string(&self) -> String {
        String::from_utf16_lossy(&self.name)
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn runs_round_trip_with_negative_and_sparse_offsets() {
        let runs = vec![
            Run { vcn: 0, lcn: Some(1000), len: 16 },
            Run { vcn: 16, lcn: None, len: 32 },
            Run { vcn: 48, lcn: Some(200), len: 0x1_0000 },
            Run { vcn: 48 + 0x1_0000, lcn: Some(70_000), len: 3 },
        ];
        let encoded = encode_runs(&runs);
        assert_eq!(decode_runs(&encoded, 0, 1 << 20).unwrap(), runs);
        // 16 clusters (one byte) at 1000 (two bytes).
        assert_eq!(encoded[0], 0x21);
    }

    #[test]
    fn known_mapping_pairs_decode() {
        // 0x21 0x18 0x34 0x56: 0x18 clusters at 0x5634, then end.
        let runs = decode_runs(&[0x21, 0x18, 0x34, 0x56, 0x00], 0, 0x10000).unwrap();
        assert_eq!(runs, vec![Run { vcn: 0, lcn: Some(0x5634), len: 0x18 }]);
        // A second run with a negative one-byte offset: 0x11 0x05 0xF0.
        let runs = decode_runs(&[0x21, 0x18, 0x34, 0x56, 0x11, 0x05, 0xf0, 0x00], 0, 0x10000).unwrap();
        assert_eq!(runs[1], Run { vcn: 0x18, lcn: Some(0x5634 - 0x10), len: 5 });
    }

    #[test]
    fn bad_runs_are_rejected_not_followed() {
        // No terminator.
        assert!(decode_runs(&[0x11, 0x05, 0x10], 0, 100).is_err());
        // Beyond the volume.
        assert!(decode_runs(&[0x11, 0x05, 0x60, 0x00], 0, 100).is_err());
        // Before the volume.
        assert!(decode_runs(&[0x11, 0x05, 0xf0, 0x00], 0, 100).is_err());
        // Zero length, oversize fields.
        assert!(decode_runs(&[0x11, 0x00, 0x10, 0x00], 0, 100).is_err());
        assert!(decode_runs(&[0x19, 0x00], 0, 100).is_err());
        assert!(decode_runs(&[0x91, 0x00], 0, 100).is_err());
        // Cut short.
        assert!(decode_runs(&[0x44, 0x01], 0, 100).is_err());
    }

    #[test]
    fn fixups_round_trip_and_detect_torn_writes() {
        let mut record = vec![0u8; 1024];
        record[0..4].copy_from_slice(b"FILE");
        put_u16(&mut record, 4, 0x30);
        put_u16(&mut record, 6, 3);
        record[510] = 0xaa;
        record[511] = 0xbb;
        record[1022] = 0xcc;
        record[1023] = 0xdd;
        let original = record.clone();
        prepare_fixups(&mut record).unwrap();
        assert_eq!(&record[510..512], &record[0x30..0x32]);
        let mut read = record.clone();
        apply_fixups(&mut read, b"FILE").unwrap();
        assert_eq!(&read[510..512], &original[510..512]);
        assert_eq!(&read[1022..1024], &original[1022..1024]);
        // A sector from an older write.
        let mut torn = record.clone();
        torn[1022] ^= 1;
        assert!(apply_fixups(&mut torn, b"FILE").is_err());
        // Wrong signature, wrong count, array out of the first sector.
        assert!(apply_fixups(&mut record.clone(), b"INDX").is_err());
        let mut bad = record.clone();
        put_u16(&mut bad, 6, 9);
        assert!(apply_fixups(&mut bad, b"FILE").is_err());
        let mut bad = record.clone();
        put_u16(&mut bad, 4, 508);
        assert!(apply_fixups(&mut bad, b"FILE").is_err());
    }

    #[test]
    fn attributes_round_trip() {
        let attr = Attr {
            kind: ATTR_DATA,
            name: "Zone".encode_utf16().collect(),
            flags: 0,
            instance: 3,
            value: AttrValue::NonResident(NonResident {
                first_vcn: 0,
                last_vcn: 9,
                runs: vec![Run { vcn: 0, lcn: Some(50), len: 10 }],
                allocated: 40960,
                size: 40000,
                initialized: 40000,
                compression_unit: 0,
            }),
            record: 7,
        };
        let raw = build_attribute(&attr);
        assert_eq!(parse_attribute(&raw, 7, 100).unwrap(), attr);
        let resident = Attr { kind: ATTR_FILE_NAME, name: Vec::new(), flags: 0, instance: 1, value: AttrValue::Resident(vec![1, 2, 3]), record: 7 };
        let raw = build_attribute(&resident);
        assert_eq!(raw.len() % 8, 0);
        assert_eq!(parse_attribute(&raw, 7, 100).unwrap(), resident);
        // A resident value claiming more than is there.
        let mut bad = raw.clone();
        put_u32(&mut bad, 16, 1000);
        assert!(parse_attribute(&bad, 7, 100).is_err());
    }

    #[test]
    fn file_names_round_trip() {
        let name = FileName {
            parent: 5 | 5 << 48,
            created: 1,
            modified: 2,
            changed: 3,
            accessed: 4,
            allocated: 4096,
            size: 10,
            flags: 0x20,
            reparse: 0,
            namespace: NAMESPACE_WIN32,
            name: "Long name.txt".encode_utf16().collect(),
        };
        assert_eq!(FileName::parse(&name.build()).unwrap(), name);
        let mut raw = name.build();
        raw[0x40] = 200;
        assert!(FileName::parse(&raw).is_err());
    }
}
