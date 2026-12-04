//! Growing the last partition of a disk image and the FAT32 volume in it
//! (drive C:, #125).
//!
//! make-disk.py gives a volume's FATs just enough entries for its
//! clusters, so a larger volume needs larger FATs; they come right before
//! the data clusters, so the data moves by what the FATs grow (a cluster
//! keeps its number: no FAT entry or directory entry changes). The grown
//! image is written beside the old one and checked (the partition table
//! and its backup, the volume as `fsck` would, every file and directory
//! where it was), then put in its place: cut off part-way, the old image is
//! as it was.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use otw_vm::fat32::Fat32FileSystem;

use crate::gpt::{Gpt, SECTOR};
use crate::PartitionFile;

/// What the volume's boot sector says of its layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub sectors_per_cluster: u32,
    pub reserved: u32,
    pub fats: u32,
    pub fat_sectors: u32,
    pub total: u32,
}

impl Layout {
    pub fn of(boot: &[u8]) -> Result<Self, String> {
        let u16_at = |o: usize| u16::from_le_bytes([boot[o], boot[o + 1]]) as u32;
        let u32_at = |o: usize| u32::from_le_bytes(boot[o..o + 4].try_into().unwrap());
        if boot[510..512] != [0x55, 0xAA] || u16_at(11) != SECTOR as u32 || u32_at(36) == 0 {
            return Err("not a FAT32 volume of 512-byte sectors".into());
        }
        Ok(Self { sectors_per_cluster: boot[13] as u32, reserved: u16_at(14), fats: boot[16] as u32, fat_sectors: u32_at(36), total: u32_at(32) })
    }

    pub fn data_start(&self) -> u32 {
        self.reserved + self.fats * self.fat_sectors
    }

    pub fn clusters(&self) -> u32 {
        (self.total - self.data_start()) / self.sectors_per_cluster
    }

    /// The layout of the volume made `total` sectors long: the same
    /// clusters, FATs as large as its clusters need (never smaller).
    pub fn grown(&self, total: u32) -> Result<Self, String> {
        let mut grown = Self { total, ..*self };
        loop {
            if grown.data_start() >= total {
                return Err("the volume would have no room for clusters".into());
            }
            let needed = ((grown.clusters() as u64 + 2) * 4).div_ceil(SECTOR) as u32;
            if needed <= grown.fat_sectors {
                break;
            }
            grown.fat_sectors = needed;
        }
        // The jump above went by the clusters the smaller FATs left: one
        // sector fewer may hold them all.
        let fits = |layout: &Self| (layout.clusters() as u64 + 2) * 4 <= layout.fat_sectors as u64 * SECTOR;
        while grown.fat_sectors > self.fat_sectors && fits(&Self { fat_sectors: grown.fat_sectors - 1, ..grown }) {
            grown.fat_sectors -= 1;
        }
        if grown.clusters() > 0x0FFF_FFF5 {
            return Err("too many clusters for FAT32".into());
        }
        Ok(grown)
    }
}

/// What growing a partition by `sectors` makes of it.
pub struct Plan {
    pub gpt: Gpt,
    pub index: usize,
    pub first: u64,
    pub old_last: u64,
    pub new_last: u64,
    pub new_disk: u64,
    pub old: Layout,
    pub new: Layout,
}

impl Plan {
    /// Clusters the volume gains.
    pub fn added_clusters(&self) -> u32 {
        self.new.clusters() - self.old.clusters()
    }
}

/// How growing partition `label` of `file` by `sectors` would go.
pub fn plan(file: &mut File, label: &str, sectors: u64) -> Result<Plan, String> {
    let gpt = Gpt::read(file)?;
    let partition = gpt.find(label)?;
    if let Some(after) = gpt.partitions().iter().find(|p| p.index != partition.index && p.last >= partition.first) {
        return Err(format!("{label} is not the disk's last partition ({} comes after it)", after.name));
    }
    let old_disk = file.metadata().map_err(|e| e.to_string())?.len() / SECTOR;
    let new_disk = old_disk + sectors;
    let new_last = partition.last + sectors;
    if new_last > gpt.last_usable(new_disk) {
        return Err(format!("{label} reaches past the disk's end"));
    }
    let mut boot = vec![0u8; SECTOR as usize];
    file.seek(SeekFrom::Start(partition.first * SECTOR)).map_err(|e| e.to_string())?;
    file.read_exact(&mut boot).map_err(|e| e.to_string())?;
    let old = Layout::of(&boot)?;
    let total = u32::try_from(new_last + 1 - partition.first).map_err(|_| "a FAT32 volume can have 2^32 sectors at most".to_string())?;
    let new = old.grown(total)?;
    Ok(Plan { gpt, index: partition.index, first: partition.first, old_last: partition.last, new_last, new_disk, old, new })
}

/// Copy `length` bytes from `from` at `source` to `to` at `target`,
/// leaving runs of zeros unwritten (`to` is new: they read as zeros, and
/// the image stays sparse).
fn copy(from: &mut File, source: u64, to: &mut File, target: u64, length: u64) -> Result<(), String> {
    const CHUNK: u64 = 1 << 20;
    let mut buffer = vec![0u8; CHUNK as usize];
    let mut done = 0;
    while done < length {
        let n = CHUNK.min(length - done) as usize;
        from.seek(SeekFrom::Start(source + done)).map_err(|e| e.to_string())?;
        from.read_exact(&mut buffer[..n]).map_err(|e| e.to_string())?;
        if buffer[..n].iter().any(|&b| b != 0) {
            to.seek(SeekFrom::Start(target + done)).map_err(|e| e.to_string())?;
            to.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
        }
        done += n as u64;
    }
    Ok(())
}

fn volume(file: File, first: u64, last: u64) -> Result<Fat32FileSystem, String> {
    let volume = Arc::new(PartitionFile { file: Mutex::new(file), offset: first * SECTOR, size: (last + 1 - first) * SECTOR });
    Fat32FileSystem::from_volume(volume).map_err(|e| e.to_string())
}

/// Every file's contents and every directory, by path.
fn tree(fs: &Fat32FileSystem, path: &str, into: &mut Vec<(String, Option<u32>, u32)>) -> Result<(), String> {
    for entry in fs.list(if path.is_empty() { "/" } else { path }).map_err(|e| e.to_string())? {
        if entry.name == "." || entry.name == ".." {
            continue;
        }
        let at = format!("{path}/{}", entry.name);
        if entry.is_directory() {
            into.push((at.clone(), None, entry.cluster));
            tree(fs, &at, into)?;
        } else {
            let data = fs.read_file_entry(&entry).map_err(|e| format!("{at}: {e}"))?;
            into.push((at, Some(otw_vm::archive::crc32::crc32(&data)), entry.cluster));
        }
    }
    Ok(())
}

/// The sound volume's tree, or what is wrong with it.
fn checked(fs: &Fat32FileSystem, what: &str) -> Result<Vec<(String, Option<u32>, u32)>, String> {
    let report = fs.check().map_err(|e| e.to_string())?;
    if !report.problems.is_empty() {
        return Err(format!("{what} has problems:\n  {}", report.problems.join("\n  ")));
    }
    let mut files = Vec::new();
    tree(fs, "", &mut files)?;
    Ok(files)
}

/// Grow partition `label` of the image at `path`, and its volume, by
/// `sectors`.
pub fn grow(path: &Path, label: &str, sectors: u64) -> Result<String, String> {
    grow_checked(path, label, sectors).map_err(|error| format!("{error}\n{} is left as it was", path.display()))
}

fn grow_checked(path: &Path, label: &str, sectors: u64) -> Result<String, String> {
    let mut old = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let plan = plan(&mut old, label, sectors)?;
    let before = checked(&volume(old.try_clone().map_err(|e| e.to_string())?, plan.first, plan.old_last)?, label)?;
    let temporary = PathBuf::from(format!("{}.growing", path.display()));
    let result = write_grown(&mut old, &plan, &temporary).and_then(|()| {
        let mut new = File::open(&temporary).map_err(|e| e.to_string())?;
        let gpt = Gpt::read(&mut new)?;
        gpt.check_backup(&mut new, plan.new_disk)?;
        let partition = gpt.find(label)?;
        if (partition.first, partition.last) != (plan.first, plan.new_last) {
            return Err("the grown partition table is not as planned".into());
        }
        let fs = volume(new, plan.first, plan.new_last)?;
        if fs.cluster_count() != plan.new.clusters() {
            return Err("the grown volume is not as planned".into());
        }
        let after = checked(&fs, &format!("{label} grown"))?;
        if after != before {
            return Err(format!("{label} grown does not hold what it held"));
        }
        Ok(())
    });
    if let Err(error) = result {
        std::fs::remove_file(&temporary).ok();
        return Err(error);
    }
    std::fs::rename(&temporary, path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mib = |clusters: u32| clusters as u64 * plan.new.sectors_per_cluster as u64 * SECTOR / (1 << 20);
    Ok(format!(
        "{label}: grown from {} to {} MiB ({} MiB of clusters added; its FATs {} sectors, were {})",
        (plan.old_last + 1 - plan.first) * SECTOR >> 20,
        (plan.new_last + 1 - plan.first) * SECTOR >> 20,
        mib(plan.added_clusters()),
        plan.new.fat_sectors,
        plan.old.fat_sectors,
    ))
}

/// Write the grown image to `temporary`.
fn write_grown(old: &mut File, plan: &Plan, temporary: &Path) -> Result<(), String> {
    let mut new = File::options().read(true).write(true).create_new(true).open(temporary).map_err(|e| format!("{}: {e}", temporary.display()))?;
    if let Ok(meta) = old.metadata() {
        new.set_permissions(meta.permissions()).ok();
    }
    new.set_len(plan.new_disk * SECTOR).map_err(|e| e.to_string())?;
    let base = plan.first * SECTOR;
    let (o, n) = (plan.old, plan.new);
    // What comes before the partition (the tables, the ESP), and the
    // volume's reserved sectors.
    copy(old, 0, &mut new, 0, base + o.reserved as u64 * SECTOR)?;
    // Each FAT, its entries for the clusters there were (the new ones free).
    for fat in 0..o.fats as u64 {
        let length = (o.clusters() as u64 + 2) * 4;
        copy(old, base + (o.reserved as u64 + fat * o.fat_sectors as u64) * SECTOR, &mut new, base + (n.reserved as u64 + fat * n.fat_sectors as u64) * SECTOR, length)?;
    }
    // The clusters, where the larger FATs end.
    let length = o.clusters() as u64 * o.sectors_per_cluster as u64 * SECTOR;
    copy(old, base + o.data_start() as u64 * SECTOR, &mut new, base + n.data_start() as u64 * SECTOR, length)?;
    // The boot sector (and its backup) says the new size; FSInfo the free
    // clusters.
    let mut boot = vec![0u8; SECTOR as usize];
    new.seek(SeekFrom::Start(base)).map_err(|e| e.to_string())?;
    new.read_exact(&mut boot).map_err(|e| e.to_string())?;
    boot[19..21].fill(0);
    boot[32..36].copy_from_slice(&n.total.to_le_bytes());
    boot[36..40].copy_from_slice(&n.fat_sectors.to_le_bytes());
    let backup = u16::from_le_bytes([boot[50], boot[51]]) as u64;
    let fsinfo = u16::from_le_bytes([boot[48], boot[49]]) as u64;
    let write = |file: &mut File, sector: u64, data: &[u8]| -> Result<(), String> {
        file.seek(SeekFrom::Start(base + sector * SECTOR)).map_err(|e| e.to_string())?;
        file.write_all(data).map_err(|e| e.to_string())
    };
    write(&mut new, 0, &boot)?;
    if backup != 0 && backup < n.reserved as u64 {
        write(&mut new, backup, &boot)?;
    }
    new.flush().map_err(|e| e.to_string())?;
    let free = volume(new.try_clone().map_err(|e| e.to_string())?, plan.first, plan.new_last)?.free_cluster_count().map_err(|e| e.to_string())?;
    let mut infos = vec![fsinfo];
    if backup != 0 {
        infos.push(backup + 1);
    }
    for sector in infos {
        if sector == 0 || sector >= n.reserved as u64 {
            continue;
        }
        let mut info = vec![0u8; SECTOR as usize];
        new.seek(SeekFrom::Start(base + sector * SECTOR)).map_err(|e| e.to_string())?;
        new.read_exact(&mut info).map_err(|e| e.to_string())?;
        if info[0..4] == 0x41615252u32.to_le_bytes() && info[484..488] == 0x61417272u32.to_le_bytes() {
            info[488..492].copy_from_slice(&free.to_le_bytes());
            info[492..496].copy_from_slice(&u32::MAX.to_le_bytes());
            write(&mut new, sector, &info)?;
        }
    }
    // The partition table, the partition longer and its backup at the
    // disk's new end.
    let mut gpt = plan.gpt.clone();
    gpt.set_last(plan.index, plan.new_last);
    gpt.write(&mut new, plan.new_disk)?;
    new.sync_all().map_err(|e| e.to_string())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::gpt::tests::scratch;

    /// An image as make-disk.py makes one: 1 MiB before the first
    /// partition, an ESP-like volume, drive C: (`c_sectors` long) last, 1
    /// MiB after it.
    pub fn image(name: &str, c_sectors: u32, sectors_per_cluster: u32) -> PathBuf {
        let path = scratch(name);
        let esp = (2048u64, 2048 + 8191);
        let c = (esp.1 + 1, esp.1 + c_sectors as u64);
        let total = c.1 + 1 + 2048;
        let mut file = File::options().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        file.set_len(total * SECTOR).unwrap();
        let write = |file: &mut File, at: u64, data: &[u8]| {
            file.seek(SeekFrom::Start(at)).unwrap();
            file.write_all(data).unwrap();
        };
        write(&mut file, esp.0 * SECTOR, &otw_vm::fat32::format(8192, 1, "OTW"));
        write(&mut file, c.0 * SECTOR, &otw_vm::fat32::format(c_sectors, sectors_per_cluster, "OTW-C"));
        Gpt::new(&[("OTW", esp.0, esp.1), ("OTW-C", c.0, c.1)]).write(&mut file, total).unwrap();
        // Something on the ESP, to see it kept.
        let fs = volume(file.try_clone().unwrap(), esp.0, esp.1).unwrap();
        fs.create_dir("/EFI").unwrap();
        fs.write_file("/EFI/BOOTX64.EFI", &[0x4D; 7000]).unwrap();
        path
    }

    pub fn drive_c(path: &Path) -> Fat32FileSystem {
        let mut file = File::options().read(true).write(true).open(path).unwrap();
        let c = Gpt::read(&mut file).unwrap().find("OTW-C").unwrap();
        volume(file, c.first, c.last).unwrap()
    }

    fn pattern(len: usize, seed: u32) -> Vec<u8> {
        (0..len as u32).map(|i| (i.wrapping_mul(2654435761).wrapping_add(seed) >> 13) as u8).collect()
    }

    /// Fill drive C: with folders and files, up to `leave` free clusters.
    fn fill(fs: &Fat32FileSystem, leave: u32) -> Vec<(String, Vec<u8>)> {
        let mut files = Vec::new();
        fs.create_dir("/Program Files").unwrap();
        fs.create_dir("/WINDOWS").unwrap();
        fs.create_dir("/WINDOWS/FONTS").unwrap();
        for i in 0..40u32 {
            let path = format!("/{}/file number {i}.bin", if i % 2 == 0 { "Program Files" } else { "WINDOWS/FONTS" });
            let data = pattern((i as usize * 3779) % 20000 + 1, i);
            fs.write_file(&path, &data).unwrap();
            files.push((path, data));
        }
        let free = fs.free_cluster_count().unwrap();
        let data = pattern(((free - leave) * fs.cluster_size()) as usize, 99);
        fs.write_file("/Program Files/big.dat", &data).unwrap();
        files.push(("/Program Files/big.dat".into(), data));
        assert_eq!(fs.free_cluster_count().unwrap(), leave);
        files
    }

    fn assert_holds(fs: &Fat32FileSystem, files: &[(String, Vec<u8>)]) {
        for (path, data) in files {
            assert_eq!(&fs.read_file(path).unwrap(), data, "{path}");
        }
    }

    #[test]
    fn a_full_drive_c_grows_and_its_data_moves_past_the_larger_fats() {
        // 4 MiB, one sector a cluster: FATs of 64 sectors, 8,032 clusters
        // in their 8,192 entries; grown by 2 MiB its 12,066 clusters need
        // FATs of 95 sectors, so the clusters move 62 sectors on.
        let path = image("grow-move.img", 8192, 1);
        let files = fill(&drive_c(&path), 0);
        let esp_before = drive_c_esp(&path);
        let message = grow(&path, "OTW-C", 4096).unwrap();
        assert!(message.contains("from 4 to 6 MiB"), "{message}");
        let fs = drive_c(&path);
        assert_eq!(fs.fat_sectors(), 95);
        assert_eq!(fs.total_sectors(), 12288);
        assert_eq!(fs.cluster_count(), 12288 - 32 - 190);
        let report = fs.check().unwrap();
        assert!(report.clean(), "{report:?}");
        assert_eq!(report.free_clusters, fs.cluster_count() - 8032);
        assert_holds(&fs, &files);
        assert_eq!(drive_c_esp(&path), esp_before);
        // The new room takes files.
        let more = pattern(1_000_000, 7);
        fs.write_file("/WINDOWS/more.bin", &more).unwrap();
        assert_eq!(fs.read_file("/WINDOWS/more.bin").unwrap(), more);
        assert!(fs.check().unwrap().clean());
        // The partition table and its backup agree on the larger disk.
        let mut file = File::open(&path).unwrap();
        let total = file.metadata().unwrap().len() / SECTOR;
        assert_eq!(total, 2048 + 8192 + 8192 + 4096 + 2048);
        let gpt = Gpt::read(&mut file).unwrap();
        gpt.check_backup(&mut file, total).unwrap();
        assert_eq!(gpt.find("OTW-C").unwrap().last, total - 2048 - 1);
        assert!(!PathBuf::from(format!("{}.growing", path.display())).exists());
        std::fs::remove_file(path).ok();
    }

    fn drive_c_esp(path: &Path) -> Vec<u8> {
        let mut file = File::open(path).unwrap();
        let mut esp = vec![0u8; 8192 * SECTOR as usize];
        file.seek(SeekFrom::Start(2048 * SECTOR)).unwrap();
        file.read_exact(&mut esp).unwrap();
        esp
    }

    #[test]
    fn a_little_growth_fits_the_fats_there_are() {
        // make-disk.py's FATs have entries for a few clusters more than
        // there are: growing by fewer keeps them, and the clusters stay.
        let path = image("grow-in-place.img", 8192, 1);
        let files = fill(&drive_c(&path), 3);
        grow(&path, "OTW-C", 64).unwrap();
        let fs = drive_c(&path);
        assert_eq!((fs.fat_sectors(), fs.cluster_count()), (64, 8032 + 64));
        assert!(fs.check().unwrap().clean());
        assert_holds(&fs, &files);
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn larger_clusters_and_a_big_growth() {
        // Drive C: as the issue's (8 KiB clusters), grown several times
        // its size.
        let path = image("grow-big.img", 16384, 16);
        let files = fill(&drive_c(&path), 1);
        grow(&path, "OTW-C", 40 * 2048).unwrap();
        let fs = drive_c(&path);
        assert_eq!(fs.total_sectors(), 16384 + 40 * 2048);
        let report = fs.check().unwrap();
        assert!(report.clean(), "{report:?}");
        assert_eq!(fs.cluster_count(), (fs.total_sectors() - 32 - 2 * fs.fat_sectors()) / 16);
        assert!((fs.cluster_count() as u64 + 2) * 4 <= fs.fat_sectors() as u64 * 512);
        assert_holds(&fs, &files);
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn only_the_last_partition_grows_and_a_broken_volume_does_not() {
        let path = image("grow-refused.img", 8192, 1);
        let before = std::fs::read(&path).unwrap();
        let error = grow(&path, "OTW", 2048).unwrap_err();
        assert!(error.contains("not the disk's last partition"), "{error}");
        assert!(grow(&path, "NOPE", 2048).unwrap_err().contains("no partition named NOPE"));
        // A cluster in two files: refused, the image as it was.
        let fs = drive_c(&path);
        fs.write_file("/a.bin", &[1; 600]).unwrap();
        fs.write_file("/b.bin", &[2; 600]).unwrap();
        let (a, b) = (fs.entry("/a.bin").unwrap().cluster, fs.entry("/b.bin").unwrap().cluster);
        let mut file = File::options().read(true).write(true).open(&path).unwrap();
        let c = Gpt::read(&mut file).unwrap().find("OTW-C").unwrap();
        for fat in 0..2u64 {
            file.seek(SeekFrom::Start((c.first + 32 + fat * 64) * SECTOR + a as u64 * 4)).unwrap();
            file.write_all(&b.to_le_bytes()).unwrap();
        }
        let broken = std::fs::read(&path).unwrap();
        assert_ne!(before, broken);
        let error = grow(&path, "OTW-C", 2048).unwrap_err();
        assert!(error.contains("in another chain"), "{error}");
        assert!(error.contains("left as it was"), "{error}");
        assert_eq!(std::fs::read(&path).unwrap(), broken);
        assert!(!PathBuf::from(format!("{}.growing", path.display())).exists());
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn layouts_grow_their_fats_as_needed() {
        let old = Layout { sectors_per_cluster: 16, reserved: 32, fats: 2, fat_sectors: 749, total: 749 * 2048 };
        // The issue's drive C: 749 MiB, 8 KiB clusters.
        assert_eq!(old.clusters(), (749 * 2048 - 32 - 2 * 749) / 16);
        assert_eq!(old.grown(old.total).unwrap(), old);
        let grown = old.grown(2 * 749 * 2048).unwrap();
        assert!(grown.fat_sectors > old.fat_sectors);
        assert!((grown.clusters() as u64 + 2) * 4 <= grown.fat_sectors as u64 * 512);
        // Not one sector more than needed.
        let smaller = Layout { fat_sectors: grown.fat_sectors - 1, ..grown };
        assert!((smaller.clusters() as u64 + 2) * 4 > smaller.fat_sectors as u64 * 512);
    }
}
