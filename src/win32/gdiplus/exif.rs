//! Image properties (PropertyItem) and the EXIF blocks of JPEG files they
//! come from and go back to: the main directory (IFD0), the EXIF
//! directory (0x8769) and the GPS one (0x8825), flattened into one list
//! of tags as GDI+ gives them, and split back by tag when a JPEG is
//! written.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::image::Property;
use super::tiff::{self, Entry, Reader};

pub const TAG_EXIF_IFD: u16 = 0x8769;
pub const TAG_GPS_IFD: u16 = 0x8825;
pub const TAG_ORIENTATION: u32 = 0x0112;

/// The properties of a JPEG file's EXIF block (APP1 "Exif\0\0").
pub fn from_jpeg(data: &[u8]) -> Vec<Property> {
    let mut at = 2;
    while at + 4 <= data.len() && data[at] == 0xFF {
        let marker = data[at + 1];
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        let len = u16::from_be_bytes([data[at + 2], data[at + 3]]) as usize;
        let body = data.get(at + 4..at + 2 + len).unwrap_or_default();
        if marker == 0xE1 && body.starts_with(b"Exif\0\0") {
            return from_tiff(&body[6..]);
        }
        at += 2 + len;
    }
    Vec::new()
}

/// The tags of a TIFF-structured EXIF block, the sub-directories' too.
pub fn from_tiff(block: &[u8]) -> Vec<Property> {
    let Some((r, first)) = Reader::header(block) else { return Vec::new() };
    let Some((ifd0, _)) = r.ifd(first) else { return Vec::new() };
    let mut out: Vec<Property> = Vec::new();
    let add = |entries: &[Entry], out: &mut Vec<Property>| {
        for e in entries {
            if e.tag != TAG_EXIF_IFD && e.tag != TAG_GPS_IFD && !out.iter().any(|p| p.id == e.tag as u32) {
                out.push(e.as_property());
            }
        }
    };
    add(&ifd0, &mut out);
    for pointer in [TAG_EXIF_IFD, TAG_GPS_IFD] {
        if let Some(offset) = tiff::find(&ifd0, pointer).and_then(|e| e.uint(0)) {
            if let Some((entries, _)) = r.ifd(offset) {
                add(&entries, &mut out);
            }
        }
    }
    out
}

/// Where a tag belongs: 0 the main directory, 1 the EXIF one, 2 GPS, or
/// nowhere (GDI+'s own tags, 0x5000 and up, are not written).
fn directory(id: u32) -> Option<usize> {
    match id {
        0..=0x1F => Some(2),
        0x5000..=0x5FFF => None,
        0x829A | 0x829D | 0x8822 | 0x8824 | 0x8827 | 0x8828 | 0x8830..=0x8835 | 0x9000..=0x9FFF | 0xA000..=0xA4FF => Some(1),
        0x10000.. => None,
        _ => Some(0),
    }
}

/// An EXIF block (TIFF structure, little-endian) of the properties, or
/// None when none of them goes in one.
pub fn to_tiff(properties: &[Property]) -> Option<Vec<u8>> {
    let mut dirs: [Vec<Entry>; 3] = Default::default();
    for p in properties {
        if let Some(d) = directory(p.id) {
            let count = (p.value.len() / tiff::type_size(p.kind).max(1)) as u32;
            dirs[d].push(Entry::new(p.id as u16, p.kind, count, p.value.clone()));
        }
    }
    if dirs.iter().all(Vec::is_empty) {
        return None;
    }
    let [mut ifd0, exif, gps] = dirs;
    // The pointers first, so the main directory's size is known.
    if !exif.is_empty() {
        ifd0.push(Entry::long(TAG_EXIF_IFD, 0));
    }
    if !gps.is_empty() {
        ifd0.push(Entry::long(TAG_GPS_IFD, 0));
    }
    let exif_at = 8 + tiff::ifd_size(&ifd0) as u32;
    let gps_at = exif_at + if exif.is_empty() { 0 } else { tiff::ifd_size(&exif) as u32 };
    for e in &mut ifd0 {
        match e.tag {
            TAG_EXIF_IFD => e.value = exif_at.to_le_bytes().to_vec(),
            TAG_GPS_IFD => e.value = gps_at.to_le_bytes().to_vec(),
            _ => {}
        }
    }
    let mut out = b"II*\0\x08\0\0\0".to_vec();
    out.extend(tiff::ifd_bytes(&ifd0, 8, 0));
    if !exif.is_empty() {
        out.extend(tiff::ifd_bytes(&exif, exif_at, 0));
    }
    if !gps.is_empty() {
        out.extend(tiff::ifd_bytes(&gps, gps_at, 0));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    #[test]
    fn properties_split_into_directories_and_come_back() {
        let props = vec![
            Property { id: TAG_ORIENTATION, kind: tiff::SHORT, value: 6u16.to_le_bytes().to_vec() },
            Property { id: 0x010F, kind: tiff::ASCII, value: b"OTW\0".to_vec() },
            Property { id: 0x9003, kind: tiff::ASCII, value: b"2026:12:07 10:00:00\0".to_vec() },
            Property { id: 0x0002, kind: tiff::RATIONAL, value: [52u32, 1, 13, 1, 0, 1].iter().flat_map(|v| v.to_le_bytes()).collect() },
            Property { id: 0x5100, kind: tiff::LONG, value: vec![0; 4] },
        ];
        let block = to_tiff(&props).unwrap();
        let back = from_tiff(&block);
        assert_eq!(back.len(), 4, "GDI+'s own tags stay out: {back:?}");
        for p in &props[..4] {
            assert!(back.contains(p), "{p:?}");
        }
        // The main directory points at the EXIF one.
        let (r, first) = Reader::header(&block).unwrap();
        let (ifd0, _) = r.ifd(first).unwrap();
        assert!(tiff::find(&ifd0, TAG_EXIF_IFD).is_some());
        assert!(tiff::find(&ifd0, 0x9003).is_none());
        assert!(to_tiff(&props[4..]).is_none());
    }

    #[test]
    fn a_jpeg_files_exif_block_is_found_before_its_scan() {
        let block = to_tiff(&[Property { id: TAG_ORIENTATION, kind: tiff::SHORT, value: vec![3, 0] }]).unwrap();
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 0, 0, 0xFF, 0xE1];
        jpeg.extend_from_slice(&((block.len() + 8) as u16).to_be_bytes());
        jpeg.extend_from_slice(b"Exif\0\0");
        jpeg.extend_from_slice(&block);
        jpeg.extend_from_slice(&[0xFF, 0xDA, 0, 2]);
        let props = from_jpeg(&jpeg);
        assert_eq!(props, [Property { id: TAG_ORIENTATION, kind: tiff::SHORT, value: vec![3, 0] }]);
    }
}
