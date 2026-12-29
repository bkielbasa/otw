//! Whether the kernel's update has room on the EFI system partition
//! (#1782), rehearsed: a FAT32 volume in memory laid out as
//! `scripts/make-disk.py` lays out the ESP, the installed kernel on it,
//! then the new one staged (by this OTW's code, or by OTW 0.5.0's, which
//! is what an installation of the 0.5.0 release runs) and installed as a
//! kernel on trial installs itself. `otw-disk kernel-room` runs it with
//! the kernel just built, and the image build fails when it does not fit.
//!
//! Why it is needed: OTW 0.5.0's images have a 40 MiB ESP. Its 22.5 MB
//! kernel and 1.4 MB symbol file leave 17.4 MB free; 0.5.0 stages a new
//! kernel beside the installed one (`STAGED.NEW`, which must fit there)
//! and its install copied the old kernel to `PREVIOUS.EFI` and the new
//! one over `BOOTX64.EFI` (two more copies). A 25.7 MB kernel fits none
//! of that ("EFI/OTW/STAGED.NEW: Full"). A packed kernel (`super::packed`)
//! is about a third its size, so 0.5.0 can stage it, and the kernel it then
//! starts installs itself with links, taking no room at all.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::sync::Arc;

use super::boot::{self, Files, Marker, BOOT_FILE, DIR, KERNEL_SYM, MARKER, PREVIOUS, PREVIOUS_SYM, STAGED, STAGED_SYM, TRIAL};
use crate::fat32::{Fat32FileSystem, MemoryVolume};

/// The ESP of every image before #1782, OTW 0.5.0's included.
pub const OLD_ESP_MIB: u32 = 40;

/// A kernel's size and its symbol file's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sizes {
    pub kernel: u64,
    pub symbols: u64,
}

impl Sizes {
    /// `percent` per cent of these sizes (125: a quarter larger).
    pub fn grown(self, percent: u64) -> Self {
        Self { kernel: self.kernel * percent / 100, symbols: self.symbols * percent / 100 }
    }
}

/// OTW 0.5.0's kernel and symbol file for `arch`, as released (the sizes
/// of the release's assets `otw-kernel.efi` and `otw-kernel.sym`, and
/// `-aarch64`).
pub fn release_0_5_0(arch: &str) -> Sizes {
    match arch {
        "aarch64" => Sizes { kernel: 18_710_528, symbols: 1_414_085 },
        _ => Sizes { kernel: 22_463_488, symbols: 1_418_571 },
    }
}

/// Whose code stages the new kernel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stager {
    /// OTW 0.5.0's, as released (its `stage_with_symbols`).
    Release050,
    /// This OTW's ([`boot::stage_with_symbols`]).
    This,
}

/// What a rehearsal found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rehearsal {
    /// Free before staging, once the new kernel was staged, once it was
    /// installed.
    pub free_before: u64,
    pub free_staged: u64,
    pub free_installed: u64,
    /// Whether the symbol file was staged with the kernel (it is left
    /// out when only the kernel fits).
    pub symbols_staged: bool,
    /// Whether the kernel before the installed one had to go.
    pub previous_dropped: bool,
}

/// The sectors per cluster `scripts/make-disk.py` gives a FAT32 partition
/// of `sectors` 512-byte sectors (at least 65525 clusters).
pub fn sectors_per_cluster(sectors: u32) -> u32 {
    let mut spc = 64;
    for candidate in [1, 2, 4, 8, 16, 32, 64] {
        spc = candidate;
        if sectors / candidate < 65525 * 2 {
            break;
        }
    }
    loop {
        if clusters(sectors, spc) >= 65525 || spc == 1 {
            return spc;
        }
        spc /= 2;
    }
}

/// The data clusters of a volume of `sectors`, `spc` to a cluster, as
/// make-disk.py lays it out (32 reserved sectors, two FATs).
fn clusters(sectors: u32, spc: u32) -> u32 {
    let fat_sectors = (sectors / spc * 4).div_ceil(512);
    (sectors - 32 - 2 * fat_sectors) / spc
}

/// A `mib` MiB ESP's data clusters and their size in bytes.
pub fn data_clusters(mib: u32) -> (u32, u64) {
    let sectors = mib * 2048;
    let spc = sectors_per_cluster(sectors);
    (clusters(sectors, spc), spc as u64 * 512)
}

/// An empty ESP of `mib` MiB as images have it, with `EFI\BOOT` and
/// `EFI\OTW`.
pub fn empty_esp(mib: u32) -> Result<Fat32FileSystem, String> {
    let sectors = mib * 2048;
    let image = crate::fat32::format(sectors, sectors_per_cluster(sectors), "OTW");
    let fs = Fat32FileSystem::from_volume(Arc::new(MemoryVolume::new(image))).map_err(|e| e.to_string())?;
    for dir in ["EFI", "EFI/BOOT", DIR] {
        fs.create_dir(dir).map_err(|e| format!("{dir}: {e}"))?;
    }
    Ok(fs)
}

/// A stand-in kernel of `len` bytes, build `stamp` (a PE header with that
/// TimeDateStamp, then filler).
pub fn stand_in_kernel(len: u64, stamp: u32) -> Vec<u8> {
    let mut image = vec![stamp as u8 ^ 0xA5; (len as usize).max(0x60)];
    image[..0x60].fill(0);
    image[..2].copy_from_slice(b"MZ");
    image[0x3C..0x40].copy_from_slice(&0x40u32.to_le_bytes());
    image[0x40..0x44].copy_from_slice(b"PE\0\0");
    image[0x48..0x4C].copy_from_slice(&stamp.to_le_bytes());
    image
}

/// A stand-in symbol file of `len` bytes for build `stamp`.
pub fn stand_in_symbols(len: u64, stamp: u32) -> Vec<u8> {
    let mut text = format!("OTW-SYMBOLS {stamp:08x}\n").into_bytes();
    text.resize((len as usize).max(text.len()), b'0');
    text
}

/// OTW 0.5.0's staging, as released (`git show
/// v0.5.0:crates/otw-fs/src/update/boot.rs`): what an installation of
/// 0.5.0 does with the kernel it downloaded. Kept to rehearse it, not to
/// run it.
pub fn stage_0_5_0(files: &dyn Files, kernel: &[u8], symbols: Option<&[u8]>, version: &str) -> Result<bool, String> {
    const STAGED_NEW: &str = "EFI/OTW/STAGED.NEW";
    files.make_dir(DIR);
    files.remove(MARKER)?;
    files.remove(TRIAL)?;
    files.remove(STAGED_NEW)?;
    files.remove(STAGED_SYM)?;
    files.write(STAGED_NEW, kernel)?;
    let mut marker = Marker::of(version, kernel);
    if !files.read(STAGED_NEW).is_some_and(|written| marker.matches(&written)) {
        let _ = files.remove(STAGED_NEW);
        return Err(String::from("the new kernel did not read back as written"));
    }
    files.remove(STAGED)?;
    files.rename(STAGED_NEW, STAGED)?;
    if let Some(symbols) = symbols.filter(|s| boot::pairs(kernel, s)) {
        let digest = super::sha256::digest(symbols);
        if files.write(STAGED_SYM, symbols).is_ok() && files.read(STAGED_SYM).is_some_and(|w| super::sha256::digest(&w) == digest) {
            marker.symbols = Some(digest);
        } else {
            let _ = files.remove(STAGED_SYM);
        }
    }
    files.write(MARKER, marker.text().as_bytes())?;
    Ok(marker.symbols.is_some())
}

/// On an ESP of `mib` MiB holding a kernel and symbol file of `installed`
/// sizes (and a kernel before it of `previous`), stage one of `new` sizes
/// as `stager` does, and install it as this OTW does (the kernel on
/// trial, its desktop up). Checks that the installed kernel is then the
/// new one and the volume is sound.
pub fn rehearse(mib: u32, installed: Sizes, previous: Option<Sizes>, new: Sizes, stager: Stager) -> Result<Rehearsal, String> {
    let fs = empty_esp(mib)?;
    let put = |path: &str, data: &[u8]| fs.write_file(path, data).map_err(|e| format!("the installed {path} does not fit: {e}"));
    put(BOOT_FILE, &stand_in_kernel(installed.kernel, 1))?;
    put(KERNEL_SYM, &stand_in_symbols(installed.symbols, 1))?;
    if let Some(previous) = previous {
        put(PREVIOUS, &stand_in_kernel(previous.kernel, 0))?;
        put(PREVIOUS_SYM, &stand_in_symbols(previous.symbols, 0))?;
    }
    put("EFI/OTW/DISPLAY.TXT", b"mode=1920x1080\n")?;
    let free_before = fs.free_bytes().unwrap_or(0);
    let (kernel, symbols) = (stand_in_kernel(new.kernel, 2), stand_in_symbols(new.symbols, 2));
    let version = "0.6.0";
    let symbols_staged = match stager {
        Stager::Release050 => stage_0_5_0(&fs, &kernel, Some(&symbols), version),
        Stager::This => boot::stage_with_symbols(&fs, &kernel, Some(&symbols), version),
    }
    .map_err(|why| format!("staging a {} byte kernel: {why}", new.kernel))?;
    let free_staged = fs.free_bytes().unwrap_or(0);
    let previous_dropped = previous.is_some() && fs.size(PREVIOUS).is_none();
    boot::install(&fs, version).map_err(|why| format!("installing it: {why}"))?;
    if fs.read_file(BOOT_FILE).ok().as_deref() != Some(&kernel[..]) {
        return Err(String::from("the new kernel is not the one installed"));
    }
    if symbols_staged && fs.read_file(KERNEL_SYM).ok().as_deref() != Some(&symbols[..]) {
        return Err(String::from("the new symbol file is not the one installed"));
    }
    let report = fs.check().map_err(|e| e.to_string())?;
    if !report.problems.is_empty() {
        return Err(format!("the ESP is not sound afterwards: {}", report.problems.join("; ")));
    }
    Ok(Rehearsal { free_before, free_staged, free_installed: fs.free_bytes().unwrap_or(0), symbols_staged, previous_dropped })
}

/// The checks `otw-disk kernel-room` makes for a kernel of `new` sizes
/// built for `arch`, on images whose ESP has `mib` MiB: each a line, and
/// whether all that must fit fits.
pub fn check(mib: u32, arch: &str, new: Sizes) -> (Vec<String>, bool) {
    check_against(mib, OLD_ESP_MIB, release_0_5_0(arch), new)
}

/// [`check`], with the old ESP's size and its kernel's (`old_mib`, `old`)
/// given.
pub fn check_against(mib: u32, old_mib: u32, old: Sizes, new: Sizes) -> (Vec<String>, bool) {
    let mb = |n: u64| format!("{:.1} MB", n as f64 / 1e6);
    let mut lines = Vec::new();
    let mut ok = true;
    let mut case = |what: &str, must: bool, result: Result<Rehearsal, String>| match result {
        Ok(r) => lines.push(format!(
            "ok    {what}: {} free before, {} once staged{}{}",
            mb(r.free_before),
            mb(r.free_staged),
            if r.symbols_staged { "" } else { ", the symbol file left out" },
            if r.previous_dropped { ", PREVIOUS.EFI removed for room" } else { "" }
        )),
        Err(why) => {
            ok &= !must;
            lines.push(format!("{}  {what}: {why}", if must { "FAIL" } else { "warn" }));
        }
    };
    let grown = new.grown(125);
    case(&format!("a {mib} MiB ESP (this image's) with two kernels a quarter larger than this one"), true, rehearse(mib, grown, Some(grown), grown, Stager::This));
    let first = rehearse(old_mib, old, None, new, Stager::Release050);
    let with_symbols = match &first {
        Ok(r) if !r.symbols_staged => Err(String::from("only the kernel fits: the first update's crash screen has no names")),
        other => other.clone(),
    };
    case(&format!("a {old_mib} MiB ESP of OTW 0.5.0, staged by 0.5.0's code"), true, first);
    case("the same, with the symbol file", false, with_symbols);
    case(&format!("a {old_mib} MiB ESP after that update, the next update"), true, rehearse(old_mib, new, Some(old), new, Stager::This));
    case("the same, the next kernel a quarter larger", false, rehearse(old_mib, new, Some(old), grown, Stager::This));
    (lines, ok)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    /// The ESP's size in build-os-image.sh (`OTW_ESP_MIB`'s default).
    fn image_esp_mib() -> u32 {
        let script = include_str!("../../../../scripts/build-os-image.sh");
        let at = script.find("ESP_MIB=\"${OTW_ESP_MIB:-").expect("build-os-image.sh sets ESP_MIB from OTW_ESP_MIB") + "ESP_MIB=\"${OTW_ESP_MIB:-".len();
        script[at..].split('}').next().unwrap().parse().unwrap()
    }

    #[test]
    fn clusters_as_make_disk_py_chooses_them() {
        // 40 MiB: 512-byte clusters (80 608 of them, as OTW 0.5.0's image
        // has); 256 MiB: 2 KiB (4 KiB would be fewer than 65 525).
        assert_eq!(sectors_per_cluster(40 * 2048), 1);
        assert_eq!(sectors_per_cluster(256 * 2048), 4);
        assert_eq!(sectors_per_cluster(1024 * 2048), 16);
        let fs = empty_esp(40).unwrap();
        assert_eq!(fs.cluster_count(), 80_608);
    }

    #[test]
    fn os_0_5_0_s_esp_has_17_4_mb_free() {
        // Measured on the release's image (otw-v0.5.0.img): 33 959 free
        // clusters of 512 bytes, 17 387 008 bytes, beside its kernel and
        // symbol file and the directories root, EFI, EFI\BOOT, EFI\OTW.
        let fs = empty_esp(OLD_ESP_MIB).unwrap();
        let old = release_0_5_0("x86_64");
        let free = fs.free_bytes().unwrap() - fs.allocated(old.kernel) - fs.allocated(old.symbols);
        assert_eq!(free, 17_387_008);
    }

    #[test]
    fn the_esp_images_are_built_with_holds_two_kernels_with_room_to_grow() {
        // Three unpacked kernels of 64 MiB (the installed one, the one
        // before it, one staged), each with 4 MiB of symbols: years of
        // growth even if kernels were not packed (they are 26 MiB now).
        let mib = image_esp_mib();
        let (clusters, cluster) = data_clusters(mib);
        let needed = 3 * ((64 << 20) + (4 << 20)) + boot::SLACK_CLUSTERS * cluster;
        assert!(clusters as u64 * cluster > needed, "{mib} MiB");
        assert!(clusters >= 65_525, "FAT32 needs 65 525 clusters, else it is FAT16, which some firmware does not boot from");
    }

    #[test]
    fn os_0_5_0_stages_a_packed_kernel_and_it_installs_itself_without_room() {
        // Scaled down 1:8 (a 5 MiB ESP, the sizes an eighth): the same
        // arithmetic, quicker. The full size is `otw-disk kernel-room`'s.
        let old = Sizes { kernel: 22_463_488 / 8, symbols: 1_418_571 / 8 };
        let packed = Sizes { kernel: 13_000_000 / 8, symbols: 1_600_000 / 8 };
        let r = rehearse(5, old, None, packed, Stager::Release050).unwrap();
        assert!(r.symbols_staged);
        // Installing takes no room (the marker goes, a notice comes).
        assert!(r.free_installed + 1024 >= r.free_staged, "{r:?}");
        // The unpacked kernel does not fit 0.5.0's staging: the bug.
        let raw = Sizes { kernel: 26_900_000 / 8, symbols: 1_600_000 / 8 };
        let failed = rehearse(5, old, None, raw, Stager::Release050).unwrap_err();
        assert!(failed.contains("STAGED.NEW: Full"), "{failed}");
        // This OTW says so in words.
        let failed = rehearse(5, old, None, raw, Stager::This).unwrap_err();
        assert!(failed.contains("the boot partition") && !failed.contains("Full"), "{failed}");
    }

    #[test]
    fn the_next_update_on_a_40_mib_esp_removes_the_kernel_before_for_room() {
        let old = Sizes { kernel: 22_463_488 / 8, symbols: 1_418_571 / 8 };
        let packed = Sizes { kernel: 13_000_000 / 8, symbols: 1_600_000 / 8 };
        let r = rehearse(5, packed, Some(old), packed, Stager::This).unwrap();
        assert!(r.previous_dropped && r.symbols_staged);
        // With room, it stays.
        let r = rehearse(16, packed, Some(old), packed, Stager::This).unwrap();
        assert!(!r.previous_dropped);
        // Room for the kernel only: staged without its symbols.
        let big = Sizes { kernel: 2_400_000, symbols: 600_000 };
        let r = rehearse(5, Sizes { kernel: 2_400_000, symbols: 100 }, None, big, Stager::This).unwrap();
        assert!(!r.symbols_staged);
    }

    #[test]
    fn the_build_s_check_fails_when_the_kernel_outgrows_the_esp() {
        // Scaled 1:8 as above: a 5 MiB "0.5.0" ESP, new images' 32 MiB.
        let old = Sizes { kernel: 22_463_488 / 8, symbols: 1_418_571 / 8 };
        let (lines, ok) = check_against(32, 5, old, Sizes { kernel: 13_000_000 / 8, symbols: 1_600_000 / 8 });
        assert!(ok && lines.iter().all(|l| l.starts_with("ok")), "{lines:?}");
        // Unpacked: 0.5.0 cannot stage it; new images still can.
        let (lines, ok) = check_against(32, 5, old, Sizes { kernel: 26_900_000 / 8, symbols: 1_600_000 / 8 });
        assert!(!ok, "{lines:?}");
        assert!(lines[0].starts_with("ok") && lines[1].starts_with("FAIL"), "{lines:?}");
        // Too large for two on the new images' ESP as well.
        let (lines, ok) = check_against(8, 5, old, Sizes { kernel: 26_900_000 / 8, symbols: 1_600_000 / 8 });
        assert!(!ok && lines[0].starts_with("FAIL"), "{lines:?}");
    }
}
