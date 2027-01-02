//! Small NTFS volume images in memory, for the file system and disk tests.

#![allow(dead_code)]

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{sync::Arc, vec::Vec};

use super::index::{self, IndexEntry, UpCase};
use super::record::*;
use super::write::RecordImage;
use super::*;

pub(crate) const RECORD: usize = 1024;
/// Records the MFT starts with.
pub(crate) const MFT_RECORDS: u64 = 64;

/// Options for a new volume.
#[derive(Clone, Copy)]
pub(crate) struct Format {
    pub size: u64,
    pub cluster: u64,
    pub version: (u8, u8),
    pub flags: u16,
    /// What the $LogFile starts with (None: emptied, 0xFF).
    pub logfile: Option<&'static [u8]>,
}

impl Default for Format {
    fn default() -> Self {
        Self { size: 8 << 20, cluster: 4096, version: (3, 1), flags: 0, logfile: None }
    }
}

pub(crate) fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

pub(crate) fn std_info(attributes: u32) -> Attr {
    let mut si = vec![0u8; 72];
    let time = nt_time(1_700_000_000);
    for at in [0, 8, 0x10, 0x18] {
        put_u64(&mut si, at, time);
    }
    put_u32(&mut si, 0x20, attributes);
    put_u32(&mut si, 0x34, 0x100);
    Attr { kind: ATTR_STANDARD_INFORMATION, name: Vec::new(), flags: 0, instance: 0, value: AttrValue::Resident(si), record: 0 }
}

pub(crate) fn file_name_of(name: &str, parent: u64, directory: bool, size: u64) -> FileName {
    let time = nt_time(1_700_000_000);
    FileName {
        parent: parent | 1 << 48,
        created: time,
        modified: time,
        changed: time,
        accessed: time,
        allocated: size.div_ceil(8) * 8,
        size,
        flags: if directory { FILE_NAME_INDEX_PRESENT } else { FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM },
        reparse: 0,
        namespace: NAMESPACE_WIN32_AND_DOS,
        name: utf16(name),
    }
}

pub(crate) fn resident(kind: u32, name: &str, value: Vec<u8>) -> Attr {
    Attr { kind, name: utf16(name), flags: 0, instance: 0, value: AttrValue::Resident(value), record: 0 }
}

pub(crate) fn non_resident(kind: u32, name: &str, lcn: u64, clusters: u64, size: u64, cluster: u64) -> Attr {
    Attr {
        kind,
        name: utf16(name),
        flags: 0,
        instance: 0,
        value: AttrValue::NonResident(NonResident {
            first_vcn: 0,
            last_vcn: clusters.max(1) - 1,
            runs: if clusters == 0 { Vec::new() } else { vec![Run { vcn: 0, lcn: Some(lcn), len: clusters }] },
            allocated: clusters * cluster,
            size,
            initialized: size,
            compression_unit: 0,
        }),
        record: 0,
    }
}

/// A new, empty NTFS volume (what mkntfs makes, in small).
pub(crate) fn format(options: Format) -> Vec<u8> {
    let cs = options.cluster;
    let mut image = vec![0u8; options.size as usize];
    let total_sectors = options.size / 512 - 1;
    let clusters = total_sectors / (cs / 512);
    let at_cluster = |n: u64| (n * cs) as usize;
    // Where things go, in clusters.
    let boot_clusters = 8192u64.div_ceil(cs);
    let mft_lcn = boot_clusters;
    let mft_clusters = (MFT_RECORDS * RECORD as u64).div_ceil(cs);
    let mirror_lcn = mft_lcn + mft_clusters;
    let mirror_clusters = (4 * RECORD as u64).div_ceil(cs);
    let log_lcn = mirror_lcn + mirror_clusters;
    let log_bytes = 64 * 1024u64;
    let log_clusters = log_bytes.div_ceil(cs);
    let bitmap_lcn = log_lcn + log_clusters;
    let bitmap_bytes = (clusters.div_ceil(8)).div_ceil(8) * 8;
    let bitmap_clusters = bitmap_bytes.div_ceil(cs);
    let upcase_lcn = bitmap_lcn + bitmap_clusters;
    let upcase_clusters = 0x20000u64.div_ceil(cs);
    let used = upcase_lcn + upcase_clusters;

    // Boot sector (and its copy at the end).
    let boot = &mut image[0..512];
    boot[0..3].copy_from_slice(&[0xeb, 0x52, 0x90]);
    boot[3..11].copy_from_slice(b"NTFS    ");
    put_u16(boot, 0x0b, 512);
    boot[0x0d] = (cs / 512) as u8;
    boot[0x15] = 0xf8;
    put_u64(boot, 0x28, total_sectors);
    put_u64(boot, 0x30, mft_lcn);
    put_u64(boot, 0x38, mirror_lcn);
    boot[0x40] = 0xf6; // 2^10: 1024-byte records
    boot[0x44] = if cs <= 4096 { (4096 / cs) as u8 } else { 0xf4 };
    put_u64(boot, 0x48, 0x1234_5678_9abc_def0);
    boot[510] = 0x55;
    boot[511] = 0xaa;
    let copy = image[0..512].to_vec();
    let last = options.size as usize - 512;
    image[last..].copy_from_slice(&copy);

    // The data of the metafiles.
    let log = &mut image[at_cluster(log_lcn)..at_cluster(log_lcn) + log_bytes as usize];
    log.fill(0xff);
    if let Some(start) = options.logfile {
        log[..start.len()].copy_from_slice(start);
    }
    let mut bitmap = vec![0u8; bitmap_bytes as usize];
    for c in (0..used).chain(clusters..bitmap_bytes * 8) {
        bitmap[(c / 8) as usize] |= 1 << (c % 8);
    }
    image[at_cluster(bitmap_lcn)..at_cluster(bitmap_lcn) + bitmap.len()].copy_from_slice(&bitmap);
    let upcase = UpCase::default().bytes();
    image[at_cluster(upcase_lcn)..at_cluster(upcase_lcn) + upcase.len()].copy_from_slice(&upcase);

    // The records.
    let mut volume_info = vec![0u8; 12];
    volume_info[8] = options.version.0;
    volume_info[9] = options.version.1;
    put_u16(&mut volume_info, 10, options.flags);
    let label: Vec<u8> = utf16("OTW NTFS").iter().flat_map(|u| u.to_le_bytes()).collect();
    let mut mft_bitmap = vec![0u8; 8];
    mft_bitmap[0] = 0xff;
    mft_bitmap[1] = 0xff;
    let metafiles: [(&str, Vec<Attr>); 12] = [
        ("$MFT", vec![non_resident(ATTR_DATA, "", mft_lcn, mft_clusters, MFT_RECORDS * RECORD as u64, cs), resident(ATTR_BITMAP, "", mft_bitmap)]),
        ("$MFTMirr", vec![non_resident(ATTR_DATA, "", mirror_lcn, mirror_clusters, 4 * RECORD as u64, cs)]),
        ("$LogFile", vec![non_resident(ATTR_DATA, "", log_lcn, log_clusters, log_bytes, cs)]),
        ("$Volume", vec![resident(ATTR_VOLUME_NAME, "", label), resident(ATTR_VOLUME_INFORMATION, "", volume_info), resident(ATTR_DATA, "", Vec::new())]),
        ("$AttrDef", vec![resident(ATTR_DATA, "", Vec::new())]),
        (".", vec![]),
        ("$Bitmap", vec![non_resident(ATTR_DATA, "", bitmap_lcn, bitmap_clusters, bitmap_bytes, cs)]),
        ("$Boot", vec![non_resident(ATTR_DATA, "", 0, boot_clusters, boot_clusters * cs, cs)]),
        ("$BadClus", vec![resident(ATTR_DATA, "", Vec::new())]),
        ("$Secure", vec![]),
        ("$UpCase", vec![non_resident(ATTR_DATA, "", upcase_lcn, upcase_clusters, 0x20000, cs)]),
        ("$Extend", vec![]),
    ];
    let empty_root = index::IndexRoot { indexed_type: ATTR_FILE_NAME, collation: 1, block_size: 4096, clusters_per_block: image[0x44], node: index::Node::default() };
    let mut records = Vec::new();
    for (number, (name, attrs)) in metafiles.into_iter().enumerate() {
        let directory = number == 5 || number == 11;
        let flags = RECORD_IN_USE | if directory { RECORD_IS_DIRECTORY } else { 0 };
        let mut record = RecordImage::fresh(number as u64, RECORD, 1, flags);
        record.links = 1;
        record.add(std_info(if directory { 0 } else { FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM }));
        let size = attrs.iter().find(|a| a.kind == ATTR_DATA).map(Attr::size).unwrap_or(0);
        record.add(resident(ATTR_FILE_NAME, "", file_name_of(name, ROOT_RECORD, directory, size).build()));
        for attr in attrs {
            record.add(attr);
        }
        if directory {
            record.add(resident(ATTR_INDEX_ROOT, "$I30", empty_root.build()));
        }
        records.push(record);
    }
    for number in 12..16u64 {
        let mut record = RecordImage::fresh(number, RECORD, 1, RECORD_IN_USE);
        record.add(std_info(0));
        records.push(record);
    }
    let mft_offset = at_cluster(mft_lcn);
    for number in 0..MFT_RECORDS {
        let record = match records.get(number as usize) {
            Some(record) => record.build(RECORD).unwrap(),
            None => RecordImage::fresh(number, RECORD, 1, 0).build(RECORD).unwrap(),
        };
        let mut bytes = record;
        prepare_fixups(&mut bytes).unwrap();
        let at = mft_offset + number as usize * RECORD;
        image[at..at + RECORD].copy_from_slice(&bytes);
        if number < 4 {
            let at = at_cluster(mirror_lcn) + number as usize * RECORD;
            image[at..at + RECORD].copy_from_slice(&bytes);
        }
    }
    image
}

/// A writable volume over an image in memory, the metafiles in the root.
pub(crate) fn mounted(options: Format) -> (Arc<MemoryVolume>, NtfsFileSystem) {
    let volume = Arc::new(MemoryVolume::new(format(options)));
    let fs = NtfsFileSystem::from_volume(volume.clone()).unwrap();
    if fs.writable() {
        let entries: Vec<IndexEntry> = (0..12u64)
            .map(|n| {
                let inode = fs.inode(n).unwrap();
                let name = inode.file_names()[0].clone();
                IndexEntry { file_ref: inode.file_ref(), key: name.build(), child: None }
            })
            .collect();
        fs.change(|state| fs.change_index(state, ROOT_RECORD, &[], entries)).unwrap();
    }
    (volume, fs)
}

/// A clean 1 MiB NTFS 3.1 image, ready to mount and write.
pub fn empty_image() -> Vec<u8> {
    mounted(Format { size: 1 << 20, ..Format::default() }).0.image()
}

/// A 1 MiB NTFS 3.1 image already marked dirty (mounted read-only).
pub fn dirty_image() -> Vec<u8> {
    format(Format { size: 1 << 20, flags: VOLUME_DIRTY, ..Format::default() })
}
