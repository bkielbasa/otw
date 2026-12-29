//! NTFS volumes made here (a small formatter, below), read and written,
//! and corrupted on purpose: what OTW does with each.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::sync::Arc;

use super::index::{IndexEntry, UpCase};
use super::record::*;
use super::write::RecordImage;
use super::*;

const RECORD: usize = 1024;
/// Records the MFT starts with.
const MFT_RECORDS: u64 = 64;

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

fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn std_info(attributes: u32) -> Attr {
    let mut si = vec![0u8; 72];
    let time = nt_time(1_700_000_000);
    for at in [0, 8, 0x10, 0x18] {
        put_u64(&mut si, at, time);
    }
    put_u32(&mut si, 0x20, attributes);
    put_u32(&mut si, 0x34, 0x100);
    Attr { kind: ATTR_STANDARD_INFORMATION, name: Vec::new(), flags: 0, instance: 0, value: AttrValue::Resident(si), record: 0 }
}

fn file_name_of(name: &str, parent: u64, directory: bool, size: u64) -> FileName {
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

fn resident(kind: u32, name: &str, value: Vec<u8>) -> Attr {
    Attr { kind, name: utf16(name), flags: 0, instance: 0, value: AttrValue::Resident(value), record: 0 }
}

fn non_resident(kind: u32, name: &str, lcn: u64, clusters: u64, size: u64, cluster: u64) -> Attr {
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
    let _ = boot_clusters;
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

fn fresh() -> (Arc<MemoryVolume>, NtfsFileSystem) {
    mounted(Format::default())
}

fn reopen(volume: &MemoryVolume) -> NtfsFileSystem {
    NtfsFileSystem::new(volume.image()).unwrap()
}

fn names(fs: &NtfsFileSystem, path: &str) -> Vec<String> {
    let mut names: Vec<String> = fs.list(path).unwrap().into_iter().map(|e| e.name).collect();
    names.sort();
    names
}

fn pattern(len: usize, seed: u32) -> Vec<u8> {
    (0..len as u32).map(|i| (i.wrapping_mul(2_654_435_761).wrapping_add(seed) >> 11) as u8).collect()
}

// ── Mounting ──

#[test]
fn only_windows_compression_unit_is_read() {
    // #352: 16 clusters of up to 4 KiB, 64 KiB; the 2^16 clusters a
    // record's byte may say were 256 MiB a unit.
    assert_eq!(compression_unit_bytes(4, 4096).unwrap(), 64 << 10);
    assert_eq!(compression_unit_bytes(4, 512).unwrap(), 8 << 10);
    assert!(compression_unit_bytes(16, 4096).is_err());
    assert!(compression_unit_bytes(0, 4096).is_err());
    assert!(compression_unit_bytes(4, 8192).is_err());
}

#[test]
fn a_new_volume_mounts_writable_with_its_geometry() {
    let (_, fs) = fresh();
    assert!(fs.writable(), "{:?}", fs.read_only_reason());
    assert_eq!(fs.volume_label(), "OTW NTFS");
    assert_eq!(fs.version(), (3, 1));
    assert_eq!(fs.cluster_size(), 4096);
    assert_eq!(fs.record_size(), 1024);
    assert_eq!(fs.serial_number(), 0x1234_5678_9abc_def0);
    // The metafiles are in the root's index but not in its listing.
    assert_eq!(names(&fs, "/"), Vec::<String>::new());
    assert!(fs.entry("$MFT").is_ok());
    assert!(fs.entry("/").unwrap().directory);
}

#[test]
fn unsafe_volumes_mount_read_only() {
    let cases: [(Format, &str); 4] = [
        (Format { flags: VOLUME_DIRTY, ..Format::default() }, "dirty"),
        (Format { version: (1, 2), ..Format::default() }, "version"),
        (Format { version: (3, 2), ..Format::default() }, "version"),
        (Format { logfile: Some(b"CHKD"), ..Format::default() }, "LogFile"),
    ];
    for (options, why) in cases {
        let volume = Arc::new(MemoryVolume::new(format(options)));
        let fs = NtfsFileSystem::from_volume(volume.clone()).unwrap();
        assert!(!fs.writable());
        assert!(fs.read_only_reason().unwrap().contains(why), "{:?}", fs.read_only_reason());
        assert!(matches!(fs.write_file("/a.txt", b"x"), Err(NtfsError::ReadOnly(_))));
        // Nothing was written.
        assert_eq!(volume.image(), format(options));
    }
    // An image in memory (no MemoryVolume) cannot be written at all.
    let fs = NtfsFileSystem::new(format(Format::default())).unwrap();
    assert!(!fs.writable());
}

/// A $LogFile restart page (fixups applied) with the given restart area.
fn restart_page(in_use: u16, flags: u16, major: u16) -> Vec<u8> {
    let mut page = vec![0u8; 4096];
    page[0..4].copy_from_slice(b"RSTR");
    put_u16(&mut page, 4, 0x1e);
    put_u16(&mut page, 6, 9);
    put_u32(&mut page, 0x10, 4096);
    put_u32(&mut page, 0x14, 4096);
    put_u16(&mut page, 0x18, 0x40);
    put_u16(&mut page, 0x1a, if major == 1 { 1 } else { 0 });
    put_u16(&mut page, 0x1c, major);
    put_u64(&mut page, 0x40, 1000);
    put_u16(&mut page, 0x40 + 0x0c, in_use);
    put_u16(&mut page, 0x40 + 0x0e, flags);
    prepare_fixups(&mut page).unwrap();
    page
}

#[test]
fn the_logfile_decides_whether_windows_left_it_clean() {
    let clean_page: &'static [u8] = Box::leak(restart_page(0xffff, 0, 1).into_boxed_slice());
    let clean_flag: &'static [u8] = Box::leak(restart_page(0, 2, 2).into_boxed_slice());
    let pending: &'static [u8] = Box::leak(restart_page(0, 0, 1).into_boxed_slice());
    let unknown: &'static [u8] = Box::leak(restart_page(0xffff, 0, 7).into_boxed_slice());
    for (start, clean) in [(clean_page, true), (clean_flag, true), (pending, false), (unknown, false)] {
        let fs = NtfsFileSystem::from_volume(Arc::new(MemoryVolume::new(format(Format { logfile: Some(start), ..Format::default() })))).unwrap();
        assert_eq!(fs.writable(), clean, "{:?}", fs.read_only_reason());
    }
}

#[test]
fn a_hibernated_windows_keeps_it_read_only() {
    let (volume, fs) = fresh();
    let mut hiberfil = vec![0u8; 8192];
    hiberfil[..4].copy_from_slice(b"HIBR");
    fs.write_file("/hiberfil.sys", &hiberfil).unwrap();
    let again = NtfsFileSystem::from_volume(Arc::new(MemoryVolume::new(volume.image()))).unwrap();
    assert!(again.read_only_reason().unwrap().contains("hibernated"));
    // Resumed and shut down: the file is zeroed.
    fs.write_file("/hiberfil.sys", &vec![0u8; 8192]).unwrap();
    let again = NtfsFileSystem::from_volume(Arc::new(MemoryVolume::new(volume.image()))).unwrap();
    assert!(again.writable());
}

#[test]
fn boot_sectors_that_are_not_ntfs_are_refused() {
    let good = format(Format::default());
    assert!(matches!(NtfsFileSystem::new(vec![0u8; 100]), Err(NtfsError::NotNtfs(_))));
    let mut fat = good.clone();
    fat[3..11].copy_from_slice(b"MSDOS5.0");
    assert!(matches!(NtfsFileSystem::new(fat), Err(NtfsError::NotNtfs(_))));
    for (offset, value) in [(0x0c, 3u8), (0x0d, 3), (0x0d, 0), (0x40, 0x7f), (0x40, 0xe0), (0x44, 0x80)] {
        let mut bad = good.clone();
        bad[offset] = value;
        assert!(NtfsFileSystem::new(bad).is_err(), "offset {offset:#x} = {value:#x}");
    }
    // The MFT beyond the volume, the volume beyond the image.
    let mut bad = good.clone();
    put_u64(&mut bad, 0x30, 1 << 40);
    assert!(NtfsFileSystem::new(bad).is_err());
    let mut bad = good.clone();
    put_u64(&mut bad, 0x28, 1 << 40);
    assert!(NtfsFileSystem::new(bad).is_err());
    // The MFT somewhere else than it says.
    let mut bad = good.clone();
    put_u64(&mut bad, 0x30, 40);
    assert!(NtfsFileSystem::new(bad).is_err());
}

// ── Files and directories ──

#[test]
fn files_are_written_read_replaced_and_removed() {
    let (volume, fs) = fresh();
    fs.write_file("/small.txt", b"Hello, NTFS\r\n").unwrap();
    let big = pattern(300_000, 1);
    fs.write_file("/big.bin", &big).unwrap();
    fs.write_file("/empty", b"").unwrap();
    let fs2 = reopen(&volume);
    assert_eq!(fs2.read_file("small.txt").unwrap(), b"Hello, NTFS\r\n");
    assert_eq!(fs2.read_file("\\BIG.BIN").unwrap(), big);
    // Without memory for all of it: an error, which ended the kernel
    // (#2853).
    let (read, refused) = crate::platform::sized::TestHeap::refusing(300_000, 0, || fs2.read_file("\\BIG.BIN"));
    assert!(refused && matches!(read, Err(NtfsError::Volume(crate::fat32::NO_MEMORY))), "{read:?}");
    assert_eq!(fs2.read_file("empty").unwrap(), b"");
    assert_eq!(fs2.read_file_at("big.bin", 1000, 10).unwrap(), big[1000..1010]);
    let entry = fs2.entry("big.bin").unwrap();
    assert_eq!(entry.size, 300_000);
    assert_eq!(entry.allocated, 300_000u64.div_ceil(4096) * 4096);
    assert!(!entry.directory);
    assert_eq!(entry.attributes & FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_ARCHIVE);
    // Replaced: bigger, smaller (back in the record), then removed.
    let bigger = pattern(1_000_000, 2);
    fs.write_file("/small.txt", &bigger).unwrap();
    assert_eq!(reopen(&volume).read_file("small.txt").unwrap(), bigger);
    fs.write_file("/big.bin", b"tiny").unwrap();
    assert_eq!(reopen(&volume).read_file("big.bin").unwrap(), b"tiny");
    assert_eq!(reopen(&volume).list("/").unwrap().iter().find(|e| e.name == "big.bin").unwrap().size, 4);
    fs.remove("/big.bin").unwrap();
    fs.remove("/small.txt").unwrap();
    assert_eq!(names(&reopen(&volume), "/"), ["empty"]);
    assert!(matches!(fs.read_file("big.bin"), Err(NtfsError::NotFound(_))));
}

#[test]
fn files_just_too_big_for_their_record_go_to_clusters() {
    let (volume, fs) = fresh();
    for size in (500..1100).step_by(7) {
        fs.write_file(&format!("/sized {size:04}.bin"), &pattern(size, size as u32)).unwrap();
    }
    let fs = reopen(&volume);
    for size in (500..1100).step_by(7) {
        assert_eq!(fs.read_file(&format!("/sized {size:04}.bin")).unwrap(), pattern(size, size as u32));
    }
}

#[test]
fn clusters_and_records_are_given_back() {
    let (volume, fs) = fresh();
    // The MFT grows once (and stays grown).
    for i in 0..20 {
        fs.write_file(&format!("/f{i}.bin"), b"x").unwrap();
    }
    for i in 0..20 {
        fs.remove(&format!("/f{i}.bin")).unwrap();
    }
    let free_before = free_clusters(&fs);
    let records_before = used_records(&fs);
    for round in 0..3 {
        for i in 0..20 {
            fs.write_file(&format!("/f{i}.bin"), &pattern(50_000 + i * 1000, round)).unwrap();
        }
        for i in 0..20 {
            fs.remove(&format!("/f{i}.bin")).unwrap();
        }
    }
    let fs = reopen(&volume);
    assert_eq!(free_clusters(&fs), free_before);
    assert_eq!(used_records(&fs), records_before);
}

fn free_clusters(fs: &NtfsFileSystem) -> u64 {
    let bitmap = fs.inode(BITMAP_RECORD).unwrap().stream(ATTR_DATA, &[]).unwrap().unwrap();
    let bytes = fs.read_attr(&bitmap, 0, bitmap.size() as usize).unwrap();
    (0..fs.total_clusters()).filter(|&c| bytes[(c / 8) as usize] & (1 << (c % 8)) == 0).count() as u64
}

fn used_records(fs: &NtfsFileSystem) -> u64 {
    let bitmap = fs.inode(MFT_RECORD).unwrap().stream(ATTR_BITMAP, &[]).unwrap().unwrap();
    let bytes = fs.read_attr(&bitmap, 0, bitmap.size() as usize).unwrap();
    bytes.iter().map(|b| b.count_ones() as u64).sum()
}

#[test]
fn directories_nest_and_must_be_empty_to_go() {
    let (volume, fs) = fresh();
    fs.create_dir("/Docs").unwrap();
    fs.create_dir("/Docs/Deep").unwrap();
    fs.write_file("/Docs/Deep/note.txt", b"deep").unwrap();
    assert!(matches!(fs.create_dir("/docs"), Err(NtfsError::AlreadyExists(_))));
    assert!(matches!(fs.create_dir("/Missing/x"), Err(NtfsError::NotFound(_))));
    assert!(matches!(fs.write_file("/Docs", b"x"), Err(NtfsError::IsADirectory(_))));
    assert!(matches!(fs.remove("/Docs"), Err(NtfsError::DirectoryNotEmpty(_))));
    assert!(matches!(fs.read_file("/Docs/Deep/note.txt/x"), Err(NtfsError::NotADirectory(_))));
    let fs2 = reopen(&volume);
    assert_eq!(names(&fs2, "/"), ["Docs"]);
    assert!(fs2.entry("docs/deep").unwrap().directory);
    assert_eq!(fs2.read_file("DOCS/DEEP/NOTE.TXT").unwrap(), b"deep");
    fs.remove("/Docs/Deep/note.txt").unwrap();
    fs.remove("/Docs/Deep").unwrap();
    fs.remove("/Docs").unwrap();
    assert_eq!(names(&reopen(&volume), "/"), Vec::<String>::new());
}

#[test]
fn bad_names_are_refused() {
    let (_, fs) = fresh();
    for name in ["/a:b", "/a*b", "/con\u{1}", "/x?", "/<x>", "/a|b", "/\"q\""] {
        assert!(matches!(fs.write_file(name, b"x"), Err(NtfsError::InvalidName(_))), "{name}");
    }
    let long = format!("/{}", "x".repeat(256));
    assert!(matches!(fs.write_file(&long, b"x"), Err(NtfsError::InvalidName(_))));
    let longest = format!("/{}", "y".repeat(255));
    fs.write_file(&longest, b"ok").unwrap();
    assert_eq!(fs.read_file(&longest).unwrap(), b"ok");
    // The metafiles are not changed.
    assert!(fs.write_file("/$MFT", b"x").is_err());
    assert!(fs.remove("/$Bitmap").is_err());
    assert!(fs.rename("/$UpCase", "/up").is_err());
}

#[test]
fn many_files_split_the_index_into_blocks_and_back() {
    let (volume, fs) = fresh();
    fs.create_dir("/Profile").unwrap();
    let count = 600;
    for i in 0..count {
        fs.write_file(&format!("/Profile/cache entry number {i:04}.bin"), &pattern(10 + i, i as u32)).unwrap();
    }
    let fs2 = reopen(&volume);
    let listed = names(&fs2, "/Profile");
    assert_eq!(listed.len(), count);
    let dir = fs2.resolve("/Profile").unwrap().0;
    assert!(dir.stream(ATTR_INDEX_ALLOCATION, &utf16("$I30")).unwrap().is_some());
    for i in (0..count).step_by(37) {
        assert_eq!(fs2.read_file(&format!("/profile/CACHE ENTRY NUMBER {i:04}.BIN")).unwrap(), pattern(10 + i, i as u32));
    }
    // Index order is $UpCase order.
    let entries = fs2.index_entries(&dir).unwrap();
    let upcase = UpCase::default();
    for pair in entries.windows(2) {
        let (a, b) = (pair[0].file_name().unwrap().name, pair[1].file_name().unwrap().name);
        assert_eq!(upcase.collate(&a, &b), core::cmp::Ordering::Less);
    }
    for i in 0..count {
        if i % 300 != 0 {
            fs.remove(&format!("/Profile/cache entry number {i:04}.bin")).unwrap();
        }
        if i == count / 2 {
            assert_eq!(names(&reopen(&volume), "/Profile").len(), count - count / 2 + 1);
        }
    }
    let fs2 = reopen(&volume);
    assert_eq!(names(&fs2, "/Profile").len(), count / 300);
    // Small again: back in the root.
    let dir = fs2.resolve("/Profile").unwrap().0;
    assert!(dir.stream(ATTR_INDEX_ALLOCATION, &utf16("$I30")).unwrap().is_none());
    assert_eq!(fs2.read_file("/Profile/cache entry number 0300.bin").unwrap(), pattern(310, 300));
}

#[test]
fn the_mft_grows_and_fragments() {
    let (volume, fs) = fresh();
    // Something right after the MFT's space, so it cannot grow in place.
    fs.write_file("/blocker.bin", &pattern(100_000, 9)).unwrap();
    for i in 0..300 {
        fs.write_file(&format!("/f{i:03}.txt"), format!("file {i}").as_bytes()).unwrap();
    }
    let fs2 = reopen(&volume);
    assert!(fs2.mft_runs().len() > 1, "{:?}", fs2.mft_runs());
    assert!(fs2.records() > MFT_RECORDS);
    for i in (0..300).step_by(13) {
        assert_eq!(fs2.read_file(&format!("/f{i:03}.txt")).unwrap(), format!("file {i}").as_bytes());
    }
    // The mirror holds the first records as they are now.
    let mirror = fs2.inode(MFTMIRR_RECORD).unwrap().stream(ATTR_DATA, &[]).unwrap().unwrap();
    let mirrored = fs2.read_attr(&mirror, 0, RECORD).unwrap();
    let mft = fs2.inode(MFT_RECORD).unwrap().stream(ATTR_DATA, &[]).unwrap().unwrap();
    assert_eq!(fs2.read_attr(&mft, 0, RECORD).unwrap(), mirrored);
}

#[test]
fn renames_move_and_replace() {
    let (volume, fs) = fresh();
    fs.create_dir("/A").unwrap();
    fs.create_dir("/B").unwrap();
    fs.write_file("/A/download.part", &pattern(70_000, 3)).unwrap();
    fs.rename("/A/download.part", "/A/setup.exe").unwrap();
    fs.rename("/A/setup.exe", "/B/Setup.exe").unwrap();
    fs.write_file("/B/old.txt", b"old").unwrap();
    fs.write_file("/B/new.txt", b"new").unwrap();
    fs.rename("/B/new.txt", "/B/old.txt").unwrap();
    // Only the case changes.
    fs.rename("/B/old.txt", "/B/OLD.TXT").unwrap();
    // A directory with what is in it.
    fs.rename("/B", "/A/B2").unwrap();
    assert!(matches!(fs.rename("/A", "/A/B2/inside"), Err(NtfsError::InvalidName(_))));
    fs.create_dir("/C").unwrap();
    assert!(matches!(fs.rename("/C", "/A"), Err(NtfsError::AlreadyExists(_))));
    let fs2 = reopen(&volume);
    assert_eq!(names(&fs2, "/"), ["A", "C"]);
    assert_eq!(names(&fs2, "/A"), ["B2"]);
    assert_eq!(names(&fs2, "/A/B2"), ["OLD.TXT", "Setup.exe"]);
    assert_eq!(fs2.read_file("/A/B2/setup.exe").unwrap(), pattern(70_000, 3));
    assert_eq!(fs2.read_file("/A/B2/old.txt").unwrap(), b"new");
    let entry = fs2.entry("/A/B2/OLD.TXT").unwrap();
    assert_eq!(entry.short_name, "OLD.TXT");
}

#[test]
fn eight_three_names_in_capitals_are_their_own_short_names() {
    let (_, fs) = fresh();
    fs.write_file("/README.TXT", b"r").unwrap();
    fs.write_file("/Long name.txt", b"l").unwrap();
    let listed = fs.list("/").unwrap();
    let readme = listed.iter().find(|e| e.name == "README.TXT").unwrap();
    assert_eq!(readme.short_name, "README.TXT");
    let long = listed.iter().find(|e| e.name == "Long name.txt").unwrap();
    assert_eq!(long.short_name, "LONGNA~1.TXT");
    assert_eq!(fs.read_file("/longna~1.txt").unwrap(), b"l");
    // The next one with the same start gets the next number; a name 8.3
    // but for its case gets itself in capitals.
    fs.write_file("/Long names.txt", b"2").unwrap();
    fs.write_file("/notes.txt", b"n").unwrap();
    fs.create_dir("/My Documents").unwrap();
    fs.write_file("/.profile settings", b"p").unwrap();
    let listed = fs.list("/").unwrap();
    let short = |name: &str| listed.iter().find(|e| e.name == name).unwrap().short_name.clone();
    assert_eq!(short("Long names.txt"), "LONGNA~2.TXT");
    assert_eq!(short("notes.txt"), "NOTES.TXT");
    assert_eq!(short("My Documents"), "MYDOCU~1");
    assert_eq!(short(".profile settings"), "PROFIL~1");
    // Renamed: new names; removed: both go.
    fs.rename("/Long name.txt", "/Another long one.txt").unwrap();
    assert_eq!(fs.entry("/anothe~1.txt").unwrap().name, "Another long one.txt");
    assert!(fs.read_file("/LONGNA~1.TXT").is_err());
    fs.remove("/ANOTHE~1.TXT").unwrap();
    assert!(fs.read_file("/Another long one.txt").is_err());
    assert_eq!(names(&fs, "/").len(), 5);
}

#[test]
fn dos_names_are_made_like_windows_makes_them() {
    assert_eq!(super::write::dos_basis("Long file name.txt"), ("LONGFILENAME".into(), "TXT".into()));
    assert_eq!(super::write::dos_basis("archive.tar.gz"), ("ARCHIVETAR".into(), "GZ".into()));
    assert_eq!(super::write::dos_basis("a+b=c.html"), ("A_B_C".into(), "HTM".into()));
    assert_eq!(super::write::dos_basis("żółw.txt"), ("___W".into(), "TXT".into()));
    assert_eq!(super::write::dos_basis("..."), ("_".into(), "".into()));
}

#[test]
fn the_volume_is_dirty_only_while_a_change_is_made() {
    let (volume, fs) = fresh();
    fs.write_file("/a.txt", b"a").unwrap();
    assert_eq!(reopen(&volume).volume_flags() & VOLUME_DIRTY, 0);
    // A refused change leaves it clean too.
    assert!(fs.remove("/missing").is_err());
    let again = NtfsFileSystem::from_volume(Arc::new(MemoryVolume::new(volume.image()))).unwrap();
    assert!(again.writable(), "{:?}", again.read_only_reason());
}

#[test]
fn a_full_volume_says_so_and_stays_consistent() {
    let (volume, fs) = fresh();
    fs.write_file("/first.txt", b"the MFT grows for the first file").unwrap();
    fs.remove("/first.txt").unwrap();
    let free = free_clusters(&fs);
    let too_big = pattern(((free + 1) * 4096) as usize, 5);
    let result = fs.write_file("/huge.bin", &too_big);
    assert!(matches!(result, Err(NtfsError::Full)), "{result:?}");
    assert_eq!(free_clusters(&reopen(&volume)), free);
    assert_eq!(names(&reopen(&volume), "/"), Vec::<String>::new());
    // Still writable afterwards.
    fs.write_file("/fits.bin", &pattern(4096 * 10, 6)).unwrap();
    assert_eq!(reopen(&volume).read_file("fits.bin").unwrap(), pattern(4096 * 10, 6));
}

#[test]
fn small_clusters_and_a_fragmented_free_space() {
    let (volume, fs) = mounted(Format { cluster: 512, ..Format::default() });
    // Holes all over: every other file removed.
    for i in 0..40 {
        fs.write_file(&format!("/h{i}"), &pattern(512 * 3, i)).unwrap();
    }
    for i in (0..40).step_by(2) {
        fs.remove(&format!("/h{i}")).unwrap();
    }
    let free = free_clusters(&fs);
    let fill = pattern(((free - 30) * 512) as usize, 77);
    fs.write_file("/fill.bin", &fill).unwrap();
    let fs2 = reopen(&volume);
    assert_eq!(fs2.read_file("fill.bin").unwrap(), fill);
    let data = fs2.resolve("fill.bin").unwrap().0.stream(ATTR_DATA, &[]).unwrap().unwrap();
    let AttrValue::NonResident(nr) = data.value else { panic!() };
    assert!(nr.runs.len() > 1);
}

// ── Hand-made structures: what Windows writes that OTW does not ──

/// Change a file's record with `edit`.
fn edit_record(fs: &NtfsFileSystem, path: &str, edit: impl FnOnce(&mut RecordImage)) {
    let number = fs.resolve(path).unwrap().0.number;
    let mut image = fs.image(number).unwrap();
    edit(&mut image);
    fs.store(&image).unwrap();
}

/// Clusters for test data, marked used.
fn clusters(fs: &NtfsFileSystem, count: u64) -> u64 {
    let runs = fs.change(|state| fs.allocate(state, count, None)).unwrap();
    assert_eq!(runs.len(), 1);
    runs[0].lcn.unwrap()
}

#[test]
fn compressed_files_are_decompressed() {
    let (volume, fs) = fresh();
    // 3 compression units of 16 clusters: compressed, all zeros (sparse),
    // and incompressible (stored whole); then a short compressed tail.
    let unit = 16 * 4096;
    let mut text: Vec<u8> = (0..).flat_map(|i| format!("line {i} of a compressible file\n").into_bytes()).take(unit).collect();
    text.extend(vec![0u8; unit]);
    text.extend(pattern(unit, 4));
    text.extend(b"the end, compressed\n".repeat(100));
    fs.write_file("/packed.txt", b"placeholder").unwrap();
    let mut runs = Vec::new();
    for (i, chunk) in text.chunks(unit).enumerate() {
        let vcn = i as u64 * 16;
        if chunk.iter().all(|&b| b == 0) {
            runs.push(Run { vcn, lcn: None, len: 16 });
            continue;
        }
        let packed = lznt1::compress(chunk);
        let stored = (packed.len() as u64).div_ceil(4096);
        let units = (chunk.len() as u64).div_ceil(4096).max(1);
        if stored >= 16 || chunk.len() < unit && stored >= units {
            let lcn = clusters(&fs, 16);
            let mut whole = chunk.to_vec();
            whole.resize(unit, 0);
            volume.write_at(lcn * 4096, &whole).unwrap();
            runs.push(Run { vcn, lcn: Some(lcn), len: 16 });
        } else {
            let lcn = clusters(&fs, stored);
            let mut bytes = packed.clone();
            bytes.resize((stored * 4096) as usize, 0);
            volume.write_at(lcn * 4096, &bytes).unwrap();
            runs.push(Run { vcn, lcn: Some(lcn), len: stored });
            runs.push(Run { vcn: vcn + stored, lcn: None, len: 16 - stored });
        }
    }
    let last_vcn = runs.last().map(|r| r.vcn + r.len - 1).unwrap();
    edit_record(&fs, "/packed.txt", |image| {
        let mut attr = image.get(ATTR_DATA, &[]).unwrap().clone();
        attr.flags = ATTR_FLAG_COMPRESSED;
        attr.value = AttrValue::NonResident(NonResident {
            first_vcn: 0,
            last_vcn,
            runs: runs.clone(),
            allocated: (last_vcn + 1) * 4096,
            size: text.len() as u64,
            initialized: text.len() as u64,
            compression_unit: 4,
        });
        image.set(attr);
    });
    let fs2 = reopen(&volume);
    assert_eq!(fs2.read_file("packed.txt").unwrap(), text);
    assert_eq!(fs2.read_file_at("packed.txt", unit as u64 - 5, 10).unwrap(), text[unit - 5..unit + 5]);
    // Written again: plain from then on.
    fs.write_file("/packed.txt", b"now plain").unwrap();
    let fs2 = reopen(&volume);
    assert_eq!(fs2.read_file("packed.txt").unwrap(), b"now plain");
    let data = fs2.resolve("packed.txt").unwrap().0.stream(ATTR_DATA, &[]).unwrap().unwrap();
    assert_eq!(data.flags & ATTR_FLAG_COMPRESSED, 0);
}

#[test]
fn sparse_files_and_uninitialized_tails_read_as_zeros() {
    let (volume, fs) = fresh();
    fs.write_file("/sparse.bin", b"placeholder").unwrap();
    let lcn = clusters(&fs, 2);
    volume.write_at(lcn * 4096, &[0xab; 8192]).unwrap();
    edit_record(&fs, "/sparse.bin", |image| {
        let mut attr = image.get(ATTR_DATA, &[]).unwrap().clone();
        attr.flags = ATTR_FLAG_SPARSE;
        attr.value = AttrValue::NonResident(NonResident {
            first_vcn: 0,
            last_vcn: 1001,
            runs: vec![Run { vcn: 0, lcn: None, len: 1000 }, Run { vcn: 1000, lcn: Some(lcn), len: 2 }],
            allocated: 1002 * 4096,
            size: 1002 * 4096,
            // The last 4096 + 100 bytes were never written.
            initialized: 1001 * 4096 - 100,
            compression_unit: 0,
        });
        image.set(attr);
    });
    let data = reopen(&volume).read_file("sparse.bin").unwrap();
    assert_eq!(data.len(), 1002 * 4096);
    assert!(data[..1000 * 4096].iter().all(|&b| b == 0));
    assert!(data[1000 * 4096..1001 * 4096 - 100].iter().all(|&b| b == 0xab));
    assert!(data[1001 * 4096 - 100..].iter().all(|&b| b == 0));
}

#[test]
fn attribute_lists_bring_in_extension_records() {
    let (volume, fs) = fresh();
    let content = pattern(20_000, 8);
    fs.write_file("/split.bin", &content).unwrap();
    let base = fs.resolve("/split.bin").unwrap().0;
    // The data moves to a record of its own; the base lists it.
    let ext = fs.change(|state| fs.allocate_record_for_test(state)).unwrap();
    let mut base_image = fs.image(base.number).unwrap();
    let data = base_image.remove(ATTR_DATA, &[]).unwrap();
    let mut ext_image = RecordImage::fresh(ext, RECORD, 1, RECORD_IN_USE);
    ext_image.base = base.file_ref();
    ext_image.add(data.clone());
    let mut list = Vec::new();
    for (kind, record, instance) in [(ATTR_STANDARD_INFORMATION, base.number, 0u16), (ATTR_FILE_NAME, base.number, 2), (ATTR_DATA, ext, 0)] {
        let mut entry = vec![0u8; 0x20];
        put_u32(&mut entry, 0, kind);
        put_u16(&mut entry, 4, 0x20);
        entry[7] = 0x1a;
        put_u64(&mut entry, 0x10, record | 1 << 48);
        put_u16(&mut entry, 0x18, instance);
        list.extend(entry);
    }
    base_image.add(resident(ATTR_ATTRIBUTE_LIST, "", list));
    fs.store(&ext_image).unwrap();
    fs.store(&base_image).unwrap();
    let fs2 = reopen(&volume);
    assert_eq!(fs2.read_file("split.bin").unwrap(), content);
    assert_eq!(fs2.entry("split.bin").unwrap().size, 20_000);
    // Not changed by OTW.
    assert!(matches!(fs.write_file("/split.bin", b"changed"), Err(NtfsError::Unsupported(_))));
    assert!(matches!(fs.remove("/split.bin"), Err(NtfsError::Unsupported(_))));
    // An extension record of another file is refused.
    let mut other = fs.image(ext).unwrap();
    other.base = 99;
    fs.store(&other).unwrap();
    assert!(reopen(&volume).read_file("split.bin").is_err());
}

#[test]
fn hard_links_dos_names_and_posix_names() {
    let (volume, fs) = fresh();
    fs.create_dir("/Docs").unwrap();
    fs.write_file("/Docs/Long document name.txt", b"shared").unwrap();
    let inode = fs.resolve("/Docs/Long document name.txt").unwrap().0;
    let docs = fs.resolve("/Docs").unwrap().0;
    let root = fs.root().unwrap().0;
    // A DOS name was made beside the long one; a second (POSIX) link goes
    // in the root.
    assert!(inode.file_names().iter().any(|n| n.namespace == NAMESPACE_DOS && n.name == utf16("LONGDO~1.TXT")));
    let mut link = inode.file_names()[0].clone();
    link.namespace = NAMESPACE_POSIX;
    link.parent = root.file_ref();
    link.name = utf16("link.txt");
    edit_record(&fs, "/Docs/Long document name.txt", |image| {
        image.add(resident(ATTR_FILE_NAME, "", link.build()));
        image.links = 2;
    });
    let entry = |name: &FileName| IndexEntry { file_ref: inode.file_ref(), key: name.build(), child: None };
    let _ = docs;
    fs.change(|state| fs.change_index(state, ROOT_RECORD, &[], vec![entry(&link)])).unwrap();

    let fs2 = reopen(&volume);
    // The DOS name is not listed, but names the file.
    let listed = fs2.list("/Docs").unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "Long document name.txt");
    assert_eq!(listed[0].short_name, "LONGDO~1.TXT");
    assert_eq!(listed[0].links, 2);
    assert_eq!(fs2.read_file("/Docs/longdo~1.txt").unwrap(), b"shared");
    assert_eq!(fs2.entry("/Docs/LONGDO~1.TXT").unwrap().name, "Long document name.txt");
    assert_eq!(fs2.read_file("/link.txt").unwrap(), b"shared");
    // To the kernel both names are one file (its MFT record) with two
    // names, so its open files, shares and locks meet across them (#1183);
    // another file is another.
    {
        use crate::filesystem::FileSystem;
        fs.write_file("/other.txt", b"other").unwrap();
        let (long, link, other) = (
            FileSystem::info(&fs, "/Docs/Long document name.txt").unwrap(),
            FileSystem::info(&fs, "/LINK.TXT").unwrap(),
            FileSystem::info(&fs, "/other.txt").unwrap(),
        );
        assert_eq!(long.file, Some(inode.number));
        assert_eq!((link.file, link.links), (long.file, 2));
        assert_eq!(FileSystem::list(&fs, "/Docs").unwrap()[0].file, long.file);
        assert!(other.file.is_some() && other.file != long.file);
        assert_eq!(other.links, 1);
        fs.remove("/other.txt").unwrap();
        // A file is found a name by its record, a long one, never its DOS
        // alias (#1240).
        let name = FileSystem::name_of(&fs, inode.number).unwrap();
        assert!(["/Docs/Long document name.txt", "/link.txt"].contains(&name.as_str()), "{name}");
        assert_eq!(FileSystem::name_of(&fs, docs.number).as_deref(), Some("/Docs"));
        assert_eq!(fs.name_of(ROOT_RECORD).unwrap(), None);
    }
    // Removing one link keeps the other (and the data).
    fs.remove("/Docs/LONGDO~1.TXT").unwrap();
    let fs2 = reopen(&volume);
    assert!(fs2.list("/Docs").unwrap().is_empty());
    assert!(fs2.read_file("/Docs/longdo~1.txt").is_err());
    assert_eq!(fs2.read_file("/link.txt").unwrap(), b"shared");
    assert_eq!(fs2.entry("/link.txt").unwrap().links, 1);
    // Its remaining name is the one found; with none left, none.
    assert_eq!(fs2.name_of(inode.number).unwrap().as_deref(), Some("/link.txt"));
    fs.remove("/link.txt").unwrap();
    assert!(reopen(&volume).list("/").unwrap().iter().all(|e| e.name != "link.txt"));
    assert_eq!(fs.name_of(inode.number).unwrap(), None);
}

/// #1657: CreateHardLink's link, made by OTW: another name of the same
/// record (POSIX, no 8.3 name), counted, kept when the first goes; a
/// name taken and a directory refused.
#[test]
fn hard_links_are_made_counted_and_outlive_the_first_name() {
    use crate::filesystem::{FileSystem, FsErrorKind};
    let (volume, fs) = fresh();
    fs.create_dir("/Docs").unwrap();
    fs.write_file("/Docs/Long document name.txt", b"shared").unwrap();
    fs.hard_link("/Docs/Long document name.txt", "/Another name for it.txt").unwrap();
    fs.hard_link("/Docs/LONGDO~1.TXT", "/Docs/b.txt").unwrap();
    let fs2 = reopen(&volume);
    let inode = fs2.resolve("/Docs/Long document name.txt").unwrap().0;
    let link = fs2.resolve("/Another name for it.txt").unwrap().0;
    assert_eq!(link.number, inode.number);
    assert_eq!(fs2.entry("/Docs/b.txt").unwrap().links, 3);
    assert!(inode.file_names().iter().filter(|n| n.name == utf16("Another name for it.txt")).all(|n| n.namespace == NAMESPACE_POSIX));
    // No 8.3 name for a link.
    assert!(!fs2.list("/").unwrap().iter().any(|e| e.short_name.starts_with("ANOTHE")));
    // Written through one name, read through the others.
    fs.write_file("/Docs/b.txt", b"written").unwrap();
    assert_eq!(reopen(&volume).read_file("/Another name for it.txt").unwrap(), b"written");
    // A name taken, a directory.
    assert!(matches!(fs.hard_link("/Docs/b.txt", "/Another name for it.txt"), Err(NtfsError::AlreadyExists(_))));
    assert!(matches!(fs.hard_link("/Docs", "/Docs2"), Err(NtfsError::IsADirectory(_))));
    assert!(fs.hard_link("/Docs/b.txt", "/Missing/c.txt").is_err());
    // The first name goes, the others stay.
    fs.remove("/Docs/Long document name.txt").unwrap();
    let fs2 = reopen(&volume);
    assert_eq!(fs2.read_file("/Docs/b.txt").unwrap(), b"written");
    assert_eq!(fs2.entry("/Another name for it.txt").unwrap().links, 2);
    assert_eq!(FileSystem::info(&fs2, "/Docs/b.txt").unwrap().links, 2);
    // Through the trait, as the kernel asks.
    FileSystem::hard_link(&fs, "/Docs/b.txt", "/Docs/c.txt").unwrap();
    assert_eq!(reopen(&volume).entry("/Docs/c.txt").unwrap().links, 3);
    assert_eq!(FileSystem::hard_link(&fs, "/Docs", "/D").unwrap_err().kind, FsErrorKind::IsADirectory);
}

#[test]
fn reparse_points_without_a_target_are_reported_not_followed() {
    let (volume, fs) = fresh();
    fs.create_dir("/Junction").unwrap();
    fs.write_file("/symlink.txt", b"").unwrap();
    let mut junction = vec![0u8; 16];
    put_u32(&mut junction, 0, IO_REPARSE_TAG_MOUNT_POINT);
    let mut symlink = vec![0u8; 16];
    put_u32(&mut symlink, 0, IO_REPARSE_TAG_SYMLINK);
    for (path, value) in [("/Junction", junction), ("/symlink.txt", symlink)] {
        edit_record(&fs, path, |image| {
            image.add(resident(ATTR_REPARSE_POINT, "", value));
            image.remove(ATTR_DATA, &[]);
        });
    }
    let fs2 = reopen(&volume);
    let listed = fs2.list("/").unwrap();
    let j = listed.iter().find(|e| e.name == "Junction").unwrap();
    assert_eq!(j.reparse_tag, IO_REPARSE_TAG_MOUNT_POINT);
    assert_ne!(j.attributes & FILE_ATTRIBUTE_REPARSE_POINT, 0);
    assert!(matches!(fs2.list("/Junction"), Err(NtfsError::ReparsePoint(_, IO_REPARSE_TAG_MOUNT_POINT))));
    assert!(matches!(fs2.read_file("/Junction/x"), Err(NtfsError::ReparsePoint(..))));
    // Cut short (no flags, no names): an error, not followed.
    assert!(matches!(fs2.read_file("/symlink.txt"), Err(NtfsError::Corrupt(_))));
    assert!(matches!(fs.write_file("/symlink.txt", b"x"), Err(NtfsError::ReparsePoint(..))));
}

/// A link's reparse data as Windows writes it (substitute name, then the
/// print name).
fn link_data(tag: u32, substitute: &str, relative: bool) -> Vec<u8> {
    let sub: Vec<u8> = substitute.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut body = Vec::new();
    for value in [0u16, sub.len() as u16, sub.len() as u16 + 2, sub.len() as u16] {
        body.extend(value.to_le_bytes());
    }
    if tag == IO_REPARSE_TAG_SYMLINK {
        body.extend(u32::from(relative).to_le_bytes());
    }
    body.extend(&sub);
    body.extend([0, 0]);
    body.extend(&sub);
    body.extend([0, 0]);
    let mut data = tag.to_le_bytes().to_vec();
    data.extend((body.len() as u16).to_le_bytes());
    data.extend([0, 0]);
    data.extend(body);
    data
}

/// Make the file or folder at `path` a link with this reparse data.
fn make_link(fs: &NtfsFileSystem, path: &str, data: Vec<u8>) {
    edit_record(fs, path, |image| {
        image.add(resident(ATTR_REPARSE_POINT, "", data));
        image.remove(ATTR_DATA, &[]);
    });
}

#[test]
fn junctions_and_symbolic_links_are_followed_within_the_volume() {
    // As on a Windows 11 disk: C:\Documents and Settings (a junction to
    // C:\Users), C:\Users\All Users (a symbolic link to C:\ProgramData),
    // and links made by hand, relative ones too.
    let (volume, fs) = fresh();
    for dir in ["/Users", "/Users/Public", "/ProgramData", "/ProgramData/App", "/Documents and Settings", "/Users/All Users", "/Test", "/Test/Sub", "/Loop"] {
        fs.create_dir(dir).unwrap();
    }
    fs.write_file("/ProgramData/App/settings.ini", b"a=1").unwrap();
    fs.write_file("/Test/target.txt", b"the target").unwrap();
    fs.write_file("/Test/Sub/up.txt", b"").unwrap();
    fs.write_file("/Test/absolute.txt", b"").unwrap();
    make_link(&fs, "/Documents and Settings", link_data(IO_REPARSE_TAG_MOUNT_POINT, "\\??\\C:\\Users", false));
    make_link(&fs, "/Users/All Users", link_data(IO_REPARSE_TAG_SYMLINK, "\\??\\C:\\ProgramData", false));
    make_link(&fs, "/Test/Sub/up.txt", link_data(IO_REPARSE_TAG_SYMLINK, "..\\target.txt", true));
    make_link(&fs, "/Test/absolute.txt", link_data(IO_REPARSE_TAG_SYMLINK, "\\??\\C:\\Test\\target.txt", false));
    make_link(&fs, "/Loop", link_data(IO_REPARSE_TAG_MOUNT_POINT, "\\??\\C:\\Loop", false));
    let fs2 = reopen(&volume);
    // Listed through the link: the target's contents.
    let mut users = names(&fs2, "/Documents and Settings");
    users.sort();
    assert_eq!(users, ["All Users", "Public"]);
    assert_eq!(names(&fs2, "/Users/All Users/App"), ["settings.ini"]);
    assert_eq!(fs2.read_file("/Documents and Settings/All Users/App/settings.ini").unwrap(), b"a=1");
    assert_eq!(fs2.read_file("/Test/Sub/up.txt").unwrap(), b"the target");
    assert_eq!(fs2.read_file("/Test/absolute.txt").unwrap(), b"the target");
    // The link itself is what its entry describes (as GetFileAttributes
    // and FindFirstFile do).
    let link = fs2.entry("/Documents and Settings").unwrap();
    assert_eq!(link.reparse_tag, IO_REPARSE_TAG_MOUNT_POINT);
    assert_ne!(link.attributes & FILE_ATTRIBUTE_REPARSE_POINT, 0);
    assert_eq!(fs2.entry("/Users/All Users/App/settings.ini").unwrap().size, 3);
    // A link to itself ends, as an error.
    assert!(matches!(fs2.list("/Loop"), Err(NtfsError::Corrupt(_))));
    // Writing through a link is refused (only reading follows links).
    assert!(matches!(fs.write_file("/Documents and Settings/x.txt", b"x"), Err(NtfsError::ReparsePoint(..))));
}

#[test]
fn named_streams_are_read_by_name() {
    // `file.txt:stream` (and `:stream:$DATA`), as CreateFile opens them.
    let (volume, fs) = fresh();
    fs.write_file("/ads.txt", b"visible").unwrap();
    edit_record(&fs, "/ads.txt", |image| image.add(resident(ATTR_DATA, "secret", b"hidden data".to_vec())));
    let fs2 = reopen(&volume);
    assert_eq!(fs2.read_file("/ads.txt").unwrap(), b"visible");
    assert_eq!(fs2.read_file("/ads.txt:secret").unwrap(), b"hidden data");
    assert_eq!(fs2.read_file("/ads.txt:secret:$DATA").unwrap(), b"hidden data");
    assert_eq!(fs2.entry("/ads.txt:secret").unwrap().size, 11);
    assert!(matches!(fs2.read_file("/ads.txt:other"), Err(NtfsError::NotFound(_))));
    assert_eq!(names(&fs2, "/"), ["ads.txt"], "streams are not files of their own");
}

#[test]
fn wof_compressed_files_read_their_compressed_stream() {
    // What `compact /exe` (and CompactOS) leave: a reparse point naming
    // the algorithm, a sparse empty unnamed stream of the file's size, the
    // data in WofCompressedData. Read before as the zeros of the sparse
    // stream; here with chunks stored as they are (XPRESS itself is tested
    // in `wof`).
    let (volume, fs) = fresh();
    let plain = pattern(10_000, 9);
    fs.write_file("/notepad.exe", b"placeholder").unwrap();
    let mut stream = Vec::new();
    for at in [4096u32, 8192] {
        stream.extend(at.to_le_bytes());
    }
    stream.extend(&plain);
    let reparse: Vec<u8> = [0x8000_0017u32, 16, 1, 2, 1, 0].iter().flat_map(|w| w.to_le_bytes()).collect();
    let lcn = clusters(&fs, 3);
    let mut stored = stream.clone();
    stored.resize(3 * 4096, 0);
    volume.write_at(lcn * 4096, &stored).unwrap();
    let size = plain.len() as u64;
    edit_record(&fs, "/notepad.exe", |image| {
        let mut data = image.get(ATTR_DATA, &[]).unwrap().clone();
        data.flags = ATTR_FLAG_SPARSE;
        data.value = AttrValue::NonResident(NonResident { first_vcn: 0, last_vcn: 2, runs: vec![Run { vcn: 0, lcn: None, len: 3 }], allocated: 3 * 4096, size, initialized: size, compression_unit: 0 });
        image.set(data);
        let mut wof = non_resident(ATTR_DATA, "WofCompressedData", lcn, 3, stream.len() as u64, 4096);
        wof.instance = 7;
        image.add(wof);
        image.add(resident(ATTR_REPARSE_POINT, "", reparse.clone()));
    });
    let fs2 = reopen(&volume);
    assert_eq!(fs2.entry("/notepad.exe").unwrap().size, size);
    assert_eq!(fs2.read_file("/notepad.exe").unwrap(), plain);
    assert_eq!(fs2.read_file_at("/notepad.exe", 4000, 200).unwrap(), plain[4000..4200]);
    let (read, refused) = crate::platform::sized::TestHeap::refusing(plain.len(), 0, || fs2.read_file("/notepad.exe"));
    assert!(refused && matches!(read, Err(NtfsError::Volume(crate::fat32::NO_MEMORY))), "{read:?}");
    // LZX is not read: an error, never zeros.
    let lzx: Vec<u8> = [0x8000_0017u32, 16, 1, 2, 1, 1].iter().flat_map(|w| w.to_le_bytes()).collect();
    edit_record(&fs, "/notepad.exe", |image| {
        image.remove(ATTR_REPARSE_POINT, &[]);
        image.add(resident(ATTR_REPARSE_POINT, "", lzx));
    });
    assert!(matches!(reopen(&volume).read_file("/notepad.exe"), Err(NtfsError::Unsupported(_))));
}

#[test]
fn times_come_from_standard_information() {
    let (_, mut fs) = fresh();
    fs.set_clock(|| 1_750_000_000);
    fs.write_file("/dated.txt", b"x").unwrap();
    let entry = fs.entry("/dated.txt").unwrap();
    assert_eq!(entry.modified, 1_750_000_000);
    assert_eq!(entry.created, 1_750_000_000);
    assert_eq!(unix_time(nt_time(1_234_567_890)), 1_234_567_890);
    assert_eq!(unix_time(0), 0);
}

// ── Corruption: errors, never panics or endless loops ──

/// Every record of the volume, with bytes changed by `seed`.
/// 300 copies of `image` with one to four bytes of one of the first 40
/// MFT records changed, made one at a time as they are asked for (all
/// 300 at once were 2.4 GB of an 8 MiB volume, #937).
fn corrupt_copies<'a>(image: &'a [u8], fs: &NtfsFileSystem, seed: u32) -> impl Iterator<Item = Vec<u8>> + 'a {
    let mft = fs.mft_runs();
    let start = mft[0].lcn.unwrap() as usize * fs.cluster_size() as usize;
    let mut state = seed;
    let mut next = move || {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
        state >> 8
    };
    (0..300).map(move |_| {
        let mut copy = image.to_vec();
        let record = (next() % 40) as usize;
        for _ in 0..1 + next() % 4 {
            let at = start + record * RECORD + (next() as usize % RECORD);
            copy[at] = next() as u8;
        }
        copy
    })
}

fn exercise(fs: &NtfsFileSystem, depth: usize, path: &str) {
    let Ok(entries) = fs.list(path) else { return };
    for entry in entries.iter().take(50) {
        let child = format!("{path}/{}", entry.name);
        let _ = fs.entry(&child);
        if entry.directory && depth < 4 {
            exercise(fs, depth + 1, &child);
        } else {
            let _ = fs.read_file(&child);
        }
    }
}

#[test]
fn corrupt_records_give_errors_not_panics() {
    let (volume, fs) = fresh();
    fs.create_dir("/Docs").unwrap();
    for i in 0..120 {
        fs.write_file(&format!("/Docs/file {i}.txt"), &pattern(100 + i * 300, i as u32)).unwrap();
    }
    fs.write_file("/a.txt", b"a").unwrap();
    let image = volume.image();
    for (n, copy) in corrupt_copies(&image, &fs, 7).enumerate() {
        let Ok(fs) = NtfsFileSystem::new(copy) else { continue };
        exercise(&fs, 0, "");
        let _ = n;
    }
}

#[test]
fn corrupt_index_blocks_give_errors_not_panics() {
    let (volume, fs) = fresh();
    fs.create_dir("/Big").unwrap();
    for i in 0..300 {
        fs.write_file(&format!("/Big/entry {i:03}"), b"x").unwrap();
    }
    let dir = fs.resolve("/Big").unwrap().0;
    let alloc = dir.stream(ATTR_INDEX_ALLOCATION, &utf16("$I30")).unwrap().unwrap();
    let AttrValue::NonResident(nr) = &alloc.value else { panic!() };
    let start = nr.runs[0].lcn.unwrap() as usize * 4096;
    let blocks = (alloc.size() / 4096) as usize;
    let image = volume.image();
    let mut seed = 99u32;
    for _ in 0..400 {
        let mut copy = image.clone();
        for _ in 0..3 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let at = start + (seed as usize >> 4) % (blocks * 4096);
            copy[at] = (seed >> 20) as u8;
        }
        let fs = NtfsFileSystem::new(copy).unwrap();
        exercise(&fs, 0, "");
        let _ = fs.read_file("/Big/entry 150");
    }
    // A block pointing at itself is a cycle, found.
    let mut copy = image.clone();
    let block = &mut copy[start..start + 4096];
    apply_fixups(block, b"INDX").unwrap();
    let rebuilt = index::build_block(4096, 0, &index::Node { entries: vec![], last_child: Some(0) }).unwrap();
    block.copy_from_slice(&rebuilt);
    let fs = NtfsFileSystem::new(copy).unwrap();
    assert!(fs.list("/Big").is_err());
}

#[test]
fn a_cut_short_image_fails_cleanly() {
    let (volume, fs) = fresh();
    fs.write_file("/big.bin", &pattern(500_000, 1)).unwrap();
    let image = volume.image();
    for len in [600usize, 20_000, 100_000, 1 << 20] {
        let mut short = image.clone();
        short.truncate(len);
        assert!(NtfsFileSystem::new(short).is_err());
    }
}

impl NtfsFileSystem {
    fn allocate_record_for_test(&self, state: &mut write::WriteState) -> Result<u64, NtfsError> {
        let _ = state;
        let bitmap = self.inode(MFT_RECORD)?.stream(ATTR_BITMAP, &[])?.unwrap();
        let bytes = self.read_attr(&bitmap, 0, bitmap.size() as usize)?;
        let number = (64..self.records()).find(|&n| bytes[(n / 8) as usize] & (1 << (n % 8)) == 0).unwrap();
        self.set_record_bit(number, true)?;
        Ok(number)
    }
}

/// SetFileAttributes on NTFS (#773): read-only, hidden, system and
/// archive in $STANDARD_INFORMATION and the directory's copies of the
/// names; a directory stays one; kept when the volume is mounted again
/// and when the file is renamed.
#[test]
fn attributes_are_set_and_kept() {
    use crate::ntfs::{FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_SYSTEM};
    let (volume, fs) = fresh();
    fs.write_file("/Read only.txt", b"r").unwrap();
    fs.create_dir("/Folder").unwrap();
    assert_eq!(fs.entry("/Read only.txt").unwrap().attributes, FILE_ATTRIBUTE_ARCHIVE);
    fs.set_attributes("/Read only.txt", FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_HIDDEN).unwrap();
    fs.set_attributes("/Folder", FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_DIRECTORY).unwrap();
    let again = reopen(&volume);
    assert_eq!(again.entry("/Read only.txt").unwrap().attributes, FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_HIDDEN);
    assert_eq!(again.entry("/READON~1.TXT").unwrap().attributes, FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_HIDDEN, "by its 8.3 name");
    let listed = again.list("/").unwrap();
    let folder = listed.iter().find(|e| e.name == "Folder").unwrap();
    assert_eq!(folder.attributes, FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_DIRECTORY);
    assert!(folder.directory);
    fs.rename("/Read only.txt", "/Folder/Moved.txt").unwrap();
    assert_eq!(fs.entry("/Folder/Moved.txt").unwrap().attributes, FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_HIDDEN);
    fs.set_attributes("/Folder/Moved.txt", 0).unwrap();
    assert_eq!(fs.entry("/Folder/Moved.txt").unwrap().attributes, 0);
    assert!(matches!(fs.set_attributes("/None.txt", 0), Err(NtfsError::NotFound(_))));
    // Temporary, offline, not content indexed and no scrub data are kept
    // too; what SetFileAttributes drops (sparse, compressed, encrypted)
    // is not set (`attr1242.c`, #1242).
    fs.set_attributes("/Folder/Moved.txt", 0x2_3120 | 0x4A00).unwrap();
    assert_eq!(reopen(&volume).entry("/Folder/Moved.txt").unwrap().attributes, 0x2_3120);
}

/// SetFileTime on NTFS (#753): the creation, write and access times go
/// to $STANDARD_INFORMATION to the 100 ns, the change time is now, and
/// the directory's copies of the names (what a listing reads) get them
/// too; a time not given stays; kept when the volume is mounted again,
/// found by the 8.3 name too, and on a directory.
#[test]
fn times_are_set_and_kept() {
    let (volume, mut fs) = fresh();
    fs.set_clock(|| 1_700_000_000);
    fs.write_file("/Long File Name.txt", b"data").unwrap();
    fs.create_dir("/Folder").unwrap();
    let before = fs.entry("/Long File Name.txt").unwrap().nt_times;
    let (created, written, accessed) = (125_000_000_000_000_001u64, 130_000_000_000_000_007u64, 133_000_000_000_001_234u64);
    fs.set_clock(|| 1_800_000_000);
    fs.set_times("/Long File Name.txt", Some(created), Some(written), None).unwrap();
    let changed = nt_time(1_800_000_000);
    assert_eq!(fs.entry("/Long File Name.txt").unwrap().nt_times, [created, written, changed, before[3]], "the access time not given stays");
    fs.set_times("/LONGFI~1.TXT", None, None, Some(accessed)).unwrap();
    fs.set_times("/Folder", Some(created), Some(written), Some(accessed)).unwrap();
    let again = reopen(&volume);
    let entry = again.entry("/Long File Name.txt").unwrap();
    assert_eq!(entry.nt_times, [created, written, changed, accessed]);
    assert_eq!(entry.modified, unix_time(written));
    assert_eq!(again.entry("/Folder").unwrap().nt_times, [created, written, changed, accessed]);
    // The index entries: what a listing that cannot read the records
    // (and Windows' dir) shows.
    let inode = again.inode(ROOT_RECORD).unwrap();
    let keys: Vec<FileName> = again.index_entries(&inode).unwrap().iter().filter_map(|e| e.file_name().ok()).collect();
    for wanted in ["Long File Name.txt", "LONGFI~1.TXT", "Folder"] {
        let key = keys.iter().find(|k| k.name_string() == wanted).unwrap_or_else(|| panic!("{wanted} in the index"));
        assert_eq!([key.created, key.modified, key.changed, key.accessed], [created, written, changed, accessed], "{wanted}");
    }
    assert!(matches!(fs.set_times("/None.txt", None, None, None), Err(NtfsError::NotFound(_))));
    // Written again, or renamed, its names in the directory keep the
    // creation time set (the rest is now, or as set).
    fs.write_file("/Long File Name.txt", b"more").unwrap();
    fs.rename("/Folder", "/Renamed Folder").unwrap();
    let inode = fs.inode(ROOT_RECORD).unwrap();
    let keys: Vec<FileName> = fs.index_entries(&inode).unwrap().iter().filter_map(|e| e.file_name().ok()).collect();
    let key = |wanted: &str| keys.iter().find(|k| k.name_string() == wanted).cloned().unwrap_or_else(|| panic!("{wanted} in the index"));
    assert_eq!(key("Long File Name.txt").created, created);
    assert_eq!(key("LONGFI~1.TXT").modified, changed, "written now");
    let renamed = key("Renamed Folder");
    assert_eq!([renamed.created, renamed.modified, renamed.accessed], [created, written, accessed]);
    // Through the FileSystem trait (FILETIMEs, as the kernel gives them,
    // #778), and what it reads back: to the 100 ns.
    let own = &fs;
    let fs: &dyn crate::filesystem::FileSystem = own;
    let (created, accessed, written) = (nt_time_ms(1_600_000_000_123) + 4567, nt_time_ms(1_600_000_001_000) + 1, nt_time_ms(1_600_000_002_000) + 9_999);
    fs.set_times("/Renamed Folder", Some(created), Some(accessed), Some(written)).unwrap();
    let info = fs.info("/Renamed Folder").unwrap();
    assert_eq!((info.created, info.accessed, info.written), (created, accessed, written));
    let entry = own.entry("/Renamed Folder").unwrap();
    assert_eq!([entry.nt_times[0], entry.nt_times[1], entry.nt_times[3]], [created, written, accessed]);
}
