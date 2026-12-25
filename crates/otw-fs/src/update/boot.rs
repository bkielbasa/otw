//! The kernel's update across restarts, kept on the EFI system partition
//! (ESP) the kernel boots from. The machine must stay bootable at every
//! step, so the kernel that boots (`EFI\BOOT\BOOTX64.EFI`) is replaced only
//! once the new one has shown it reaches the desktop:
//!
//! 1. **Staged** (the shell, an administrator agreeing): the new kernel,
//!    its signature and SHA-256 checked, is written as `EFI\OTW\STAGED.NEW`,
//!    read back and checked, renamed `STAGED.EFI`; then its marker
//!    `STAGED.TXT` (version, size, SHA-256) is written. The marker is what
//!    makes it staged: without it a `STAGED.EFI` is ignored. The kernel's
//!    symbol file, when the release has one (#486), is staged with it as
//!    `STAGED.SYM`, its SHA-256 in the marker (`symbols=`).
//! 2. **Tried** (the next start, before ExitBootServices): the installed
//!    kernel counts the attempt in `TRIAL.TXT` *first*, then checks
//!    `STAGED.EFI` against the marker and starts it (UEFI LoadImage and
//!    StartImage), telling it it is on trial (its load options).
//! 3. **Installed** (the new kernel, once its desktop is up): the old
//!    `BOOTX64.EFI` is kept as `EFI\OTW\PREVIOUS.EFI` (and its symbol file
//!    `KERNEL.SYM`, when it is that kernel's, as `PREVIOUS.SYM`), the new
//!    one replaces `BOOTX64.EFI` and its symbol file `KERNEL.SYM` (none
//!    staged: `KERNEL.SYM` is removed), "updated" is noted for the desktop
//!    (`NOTICE.TXT`) and the staging is removed. None of it is a copy
//!    ([`Files::link`], #1782): `PREVIOUS.EFI` is a second name for the
//!    old kernel's clusters, `BOOTX64.EFI` is then pointed at the staged
//!    kernel's, and the staging's names go. Installing takes no free
//!    space, so a partition with room for the staged kernel beside the
//!    installed one is enough (the 40 MiB of OTW 0.5.0's images had no
//!    room for a third and a fourth copy).
//! 4. **Rolled back**: when a start finds the attempts used up
//!    ([`MAX_ATTEMPTS`]: the new kernel never reached its desktop, or could
//!    not even be started), the installed kernel — which never stopped
//!    being `BOOTX64.EFI` — refuses that version from then on
//!    (`REFUSED.TXT`), notes it for the desktop and removes the staging. A
//!    kernel on trial that stops (a blue screen) restarts the machine
//!    after a few seconds, so this happens on its own. A start whose boot
//!    path did not try a staged kernel at all (the firmware did not read
//!    the marker, or could not count the attempt) refuses it the same way
//!    ([`refuse_untried`], #2178), so that no start after it boots the old
//!    kernel while the desktop says "restart to finish".
//!
//! Files are replaced with [`Files::write`]: on OTW's FAT32 that writes
//! the new contents to free clusters and then switches the directory entry
//! to them in one sector write, so a power cut leaves the old file or the
//! new one, never neither (renaming over a file would remove the old
//! name first). New files are written under a temporary name and renamed.
//! A link is one directory write as well; between it and the removal of
//! the staging's name two entries share clusters, so [`Files::remove`]
//! gives a kernel file's clusters back only when no other kernel file
//! ([`KERNEL_FILES`]) has them. Each power cut and what the next start
//! makes of it is a test (`boot_power_tests.rs`).
//!
//! A kernel and its symbol file are two files, so no write pairs them: the
//! crash screen uses a symbol file only when its timestamp is the running
//! image's (see [`pairs`]), and a cut between the two writes leaves at
//! worst a kernel whose symbols are not used until [`finish`] puts them
//! in place at the next start.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::failed;
use super::sha256;
use super::version::Version;

/// The kernel path the UEFI firmware boots for `arch`.
pub const fn boot_file_for_arch(arch: &str) -> &'static str {
    if matches!(arch.as_bytes(), b"aarch64") {
        "EFI/BOOT/BOOTAA64.EFI"
    } else {
        "EFI/BOOT/BOOTX64.EFI"
    }
}

/// The kernel the firmware boots.
#[cfg(all(not(feature = "std"), target_arch = "aarch64"))]
pub const BOOT_FILE: &str = "EFI/BOOT/BOOTAA64.EFI";
/// The kernel the firmware boots.
#[cfg(not(all(not(feature = "std"), target_arch = "aarch64")))]
pub const BOOT_FILE: &str = "EFI/BOOT/BOOTX64.EFI";
pub const DIR: &str = "EFI/OTW";
pub const STAGED: &str = "EFI/OTW/STAGED.EFI";
const STAGED_NEW: &str = "EFI/OTW/STAGED.NEW";
pub const MARKER: &str = "EFI/OTW/STAGED.TXT";
pub const TRIAL: &str = "EFI/OTW/TRIAL.TXT";
pub const PREVIOUS: &str = "EFI/OTW/PREVIOUS.EFI";
/// The installed kernel's symbol file (function names for the crash
/// screen, `otw_vm::kernel::crash::Symbols`).
pub const KERNEL_SYM: &str = "EFI/OTW/KERNEL.SYM";
/// `PREVIOUS.EFI`'s symbol file.
pub const PREVIOUS_SYM: &str = "EFI/OTW/PREVIOUS.SYM";
/// The staged kernel's symbol file.
pub const STAGED_SYM: &str = "EFI/OTW/STAGED.SYM";
/// Every place a kernel's symbol file may be: the crash screen takes the
/// one whose timestamp is the running image's.
pub const SYMBOL_FILES: [&str; 3] = [KERNEL_SYM, STAGED_SYM, PREVIOUS_SYM];
pub const REFUSED: &str = "EFI/OTW/REFUSED.TXT";
pub const NOTICE: &str = "EFI/OTW/NOTICE.TXT";
/// The kernels and symbol files: the files that may be links of each
/// other's clusters while an update is installed.
pub const KERNEL_FILES: [&str; 7] = [BOOT_FILE, PREVIOUS, STAGED, STAGED_NEW, KERNEL_SYM, PREVIOUS_SYM, STAGED_SYM];
/// What staging keeps free besides the kernel and its symbols, in
/// clusters: the marker, the attempts, a notice and a directory grown by a
/// cluster or two.
pub const SLACK_CLUSTERS: u64 = 8;

/// [`SLACK_CLUSTERS`] in bytes, on `files`.
fn slack(files: &dyn Files) -> u64 {
    SLACK_CLUSTERS * files.allocated(1)
}
/// The same paths as the firmware names them.
pub const STAGED_UEFI: &str = "\\EFI\\OTW\\STAGED.EFI";
pub const MARKER_UEFI: &str = "\\EFI\\OTW\\STAGED.TXT";
pub const TRIAL_UEFI: &str = "\\EFI\\OTW\\TRIAL.TXT";
/// The load options a kernel on trial is started with.
pub const TRIAL_OPTION: &str = "OTW-TRIAL";
/// Starts a staged kernel gets to reach its desktop.
pub const MAX_ATTEMPTS: u32 = 3;

/// What the update keeps its files on: the ESP (OTW's FAT32 driver).
pub trait Files {
    fn read(&self, path: &str) -> Option<Vec<u8>>;
    /// Make `path` hold `data`, atomically (the old contents or the new,
    /// whatever happens).
    fn write(&self, path: &str, data: &[u8]) -> Result<(), String>;
    /// Rename `from` to `to` (no file at `to`).
    fn rename(&self, from: &str, to: &str) -> Result<(), String>;
    /// Remove `path`; nothing there is fine. Its data stays when another
    /// of the [`KERNEL_FILES`] has it (a link).
    fn remove(&self, path: &str) -> Result<(), String>;
    /// Make `to` hold what `from` holds without copying it (`from` keeps
    /// it): one directory write, no free space taken. What `to` held is
    /// given back unless another of the [`KERNEL_FILES`] has it.
    fn link(&self, from: &str, to: &str) -> Result<(), String>;
    fn make_dir(&self, path: &str);
    /// The bytes free, when known.
    fn free_bytes(&self) -> Option<u64>;
    /// The bytes a file of `len` bytes takes (whole clusters).
    fn allocated(&self, len: u64) -> u64;
    /// The size of the file at `path`, if there is one.
    fn size(&self, path: &str) -> Option<u64>;
    /// Whether the files at `a` and `b` are one file's clusters (a link).
    fn same_data(&self, a: &str, b: &str) -> bool;
    /// Give back the room no file has (lost to a write cut off part-way).
    fn reclaim(&self) {}
}

/// Whether the file at `path` shares its clusters with another of the
/// kernel's files.
fn shared(files: &dyn Files, path: &str) -> bool {
    KERNEL_FILES.iter().any(|&other| other != path && files.same_data(path, other))
}

impl Files for crate::fat32::Fat32FileSystem {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.read_file(path).ok()
    }

    fn write(&self, path: &str, data: &[u8]) -> Result<(), String> {
        self.write_file(path, data).map_err(|e| format!("{path}: {e:?}"))
    }

    fn rename(&self, from: &str, to: &str) -> Result<(), String> {
        crate::fat32::Fat32FileSystem::rename(self, from, to).map_err(|e| format!("{from}: {e:?}"))
    }

    fn remove(&self, path: &str) -> Result<(), String> {
        if self.entry(path).is_err() {
            return Ok(());
        }
        let removed = if shared(self, path) { self.forget(path) } else { crate::fat32::Fat32FileSystem::remove(self, path) };
        removed.map_err(|e| format!("{path}: {e:?}"))
    }

    fn link(&self, from: &str, to: &str) -> Result<(), String> {
        let free_old = !shared(self, to);
        crate::fat32::Fat32FileSystem::link(self, from, to, free_old).map_err(|e| format!("{to}: {e:?}"))
    }

    fn make_dir(&self, path: &str) {
        let _ = self.create_dir(path);
    }

    fn free_bytes(&self) -> Option<u64> {
        Some(self.free_cluster_count().ok()? as u64 * self.cluster_size() as u64)
    }

    fn allocated(&self, len: u64) -> u64 {
        crate::fat32::Fat32FileSystem::allocated(self, len)
    }

    fn size(&self, path: &str) -> Option<u64> {
        self.entry(path).ok().filter(|e| !e.is_directory()).map(|e| e.size as u64)
    }

    fn same_data(&self, a: &str, b: &str) -> bool {
        matches!((self.first_cluster(a), self.first_cluster(b)), (Ok(x), Ok(y)) if x >= 2 && x == y)
    }

    fn reclaim(&self) {
        let _ = self.free_lost_clusters();
    }
}

/// The COFF TimeDateStamp of PE image `image` (what a symbol file names
/// as its build).
pub fn pe_timestamp(image: &[u8]) -> Option<u32> {
    let at = u32::from_le_bytes(image.get(0x3C..0x40)?.try_into().ok()?) as usize;
    if image.get(..2)? != b"MZ" || image.get(at..at.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    Some(u32::from_le_bytes(image.get(at + 8..at + 12)?.try_into().ok()?))
}

/// The build a symbol file is for: its first line, `OTW-SYMBOLS
/// <timestamp, hex>`.
pub fn symbols_timestamp(symbols: &[u8]) -> Option<u32> {
    let first = symbols.split(|&b| b == b'\n').next()?;
    let hex = core::str::from_utf8(first).ok()?.strip_prefix("OTW-SYMBOLS ")?.trim();
    u32::from_str_radix(hex, 16).ok()
}

/// Whether `symbols` are kernel image `kernel`'s.
pub fn pairs(kernel: &[u8], symbols: &[u8]) -> bool {
    matches!((pe_timestamp(kernel), symbols_timestamp(symbols)), (Some(a), Some(b)) if a == b)
}

/// `STAGED.TXT`: the kernel waiting in `STAGED.EFI`, and the SHA-256 of
/// its symbol file in `STAGED.SYM` when one is staged with it (written
/// last: a kernel that reads markers in a 256-byte buffer, at boot, finds
/// the kernel's fields first; one that does not know `symbols=` ignores
/// it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker {
    pub version: String,
    pub size: u64,
    pub sha256: [u8; 32],
    pub symbols: Option<[u8; 32]>,
}

impl Marker {
    pub fn of(version: &str, bytes: &[u8]) -> Self {
        Self { version: version.into(), size: bytes.len() as u64, sha256: sha256::digest(bytes), symbols: None }
    }

    pub fn text(&self) -> String {
        let mut text = format!("version={}\nsize={}\nsha256={}\n", self.version, self.size, sha256::hex(&self.sha256));
        if let Some(symbols) = &self.symbols {
            text.push_str(&format!("symbols={}\n", sha256::hex(symbols)));
        }
        text
    }

    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let marker = MarkerRef::parse(bytes)?;
        Version::parse(marker.version)?;
        let symbols = core::str::from_utf8(bytes)
            .ok()?
            .lines()
            .find_map(|line| line.trim().strip_prefix("symbols=").map(str::trim))
            .and_then(sha256::from_hex::<32>);
        Some(Self { version: marker.version.into(), size: marker.size, sha256: marker.sha256, symbols })
    }

    /// Whether `bytes` are the staged symbol file.
    pub fn symbols_match(&self, bytes: &[u8]) -> bool {
        self.symbols == Some(sha256::digest(bytes))
    }

    /// Whether `bytes` are the staged kernel.
    pub fn matches(&self, bytes: &[u8]) -> bool {
        bytes.len() as u64 == self.size && sha256::digest(bytes) == self.sha256
    }
}

/// A marker read where nothing may be allocated (the boot path, before
/// the kernel has its heap): the version borrowed from the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarkerRef<'a> {
    pub version: &'a str,
    pub size: u64,
    pub sha256: [u8; 32],
}

impl<'a> MarkerRef<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let text = core::str::from_utf8(bytes).ok()?;
        let field = |key: &str| text.lines().find_map(|line| line.trim().strip_prefix(key)?.strip_prefix('=').map(str::trim));
        let version = field("version")?;
        if !super::version::safe_version(version) {
            return None;
        }
        Some(Self { version, size: field("size")?.parse().ok()?, sha256: sha256::from_hex::<32>(field("sha256")?)? })
    }

    /// Whether `bytes` are the staged kernel.
    pub fn matches(&self, bytes: &[u8]) -> bool {
        bytes.len() as u64 == self.size && sha256::digest(bytes) == self.sha256
    }
}

/// `TRIAL.TXT`, always the same length (the firmware's file writes then
/// need no truncating).
pub fn attempts_text(attempts: u32) -> [u8; 11] {
    let mut text = *b"attempts=0\n";
    text[9] = b'0' + attempts.min(9) as u8;
    text
}

/// The attempts `TRIAL.TXT` counts (0 when there is none, or it is not
/// readable).
pub fn parse_attempts(bytes: &[u8]) -> u32 {
    core::str::from_utf8(bytes)
        .ok()
        .and_then(|t| t.trim().strip_prefix("attempts="))
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or(0)
}

/// What the kernel booting does about an update, before ExitBootServices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Nothing to do: boot.
    Boot,
    /// Count attempt `attempts` in `TRIAL.TXT`, then start the staged
    /// kernel on trial (and boot this one if that fails).
    Try { attempts: u32 },
    /// The staged kernel had its attempts: refuse it, boot this one.
    RollBack,
    /// The staged kernel is this one (it was installed, and the staging
    /// not yet removed): remove it, boot.
    CleanUp,
}

/// Decide, for a kernel of version `own` (`on_trial`: started by another
/// kernel to try it), with the staged kernel's version and the attempts
/// so far. Allocates nothing (the boot path has no heap yet).
pub fn decide(own: &str, on_trial: bool, staged: Option<&str>, attempts: u32) -> Decision {
    if on_trial {
        return Decision::Boot;
    }
    match staged {
        None if attempts > 0 => Decision::CleanUp,
        None => Decision::Boot,
        Some(version) if version == own => Decision::CleanUp,
        Some(_) if attempts >= MAX_ATTEMPTS => Decision::RollBack,
        Some(_) => Decision::Try { attempts: attempts + 1 },
    }
}

/// The staged kernel's marker, if one is staged.
pub fn staged(files: &dyn Files) -> Option<Marker> {
    Marker::parse(&files.read(MARKER)?)
}

/// Stage `kernel` (checked already: the release's signed SHA-256) as
/// version `version`, for the next start.
pub fn stage(files: &dyn Files, kernel: &[u8], version: &str) -> Result<(), String> {
    stage_with_symbols(files, kernel, None, version).map(|_| ())
}

/// Stage `kernel` and its symbol file `symbols` (both checked already
/// against the release's signed SHA-256s). A symbol file that is not this
/// kernel's ([`pairs`]) is left out. Returns whether the symbol file was
/// staged.
pub fn stage_with_symbols(files: &dyn Files, kernel: &[u8], symbols: Option<&[u8]>, version: &str) -> Result<bool, String> {
    // The marker would not be read back (or would read as other fields).
    if !super::version::safe_version(version) {
        return Err(format!("{version:?} cannot be staged as a version"));
    }
    files.make_dir(DIR);
    // An earlier staging is void before any of it is replaced (the marker
    // first: without it the rest is ignored), and its room is free again.
    files.remove(MARKER)?;
    files.remove(TRIAL)?;
    files.remove(STAGED_NEW)?;
    files.remove(STAGED_SYM)?;
    files.remove(STAGED)?;
    // What a write cut off by the power left (a kernel's worth, on an ESP
    // that has room for one) is given back.
    files.reclaim();
    let symbols = symbols.filter(|s| pairs(kernel, s));
    let symbols = match make_room(files, kernel.len() as u64, symbols.map_or(0, |s| s.len() as u64))? {
        Room::WithSymbols => symbols,
        Room::KernelOnly => None,
    };
    // A partition fuller than it said (a write refused for room): the
    // same plain words, never the file system's "Full".
    let no_room = |why: String| match files.free_bytes() {
        Some(free) if why.ends_with(": Full") => no_room_text(files.allocated(kernel.len() as u64) + slack(files), free),
        _ => why,
    };
    if let Err(why) = files.write(STAGED_NEW, kernel) {
        let message = no_room(why);
        let _ = files.remove(STAGED_NEW);
        return Err(message);
    }
    let mut marker = Marker::of(version, kernel);
    if !files.read(STAGED_NEW).is_some_and(|written| marker.matches(&written)) {
        let _ = files.remove(STAGED_NEW);
        return Err(String::from("the new kernel did not read back as written"));
    }
    files.rename(STAGED_NEW, STAGED)?;
    // The symbols are a help, not the update: a symbol file that cannot
    // be staged leaves the kernel staged without it.
    if let Some(symbols) = symbols {
        let digest = sha256::digest(symbols);
        if files.write(STAGED_SYM, symbols).is_ok() && files.read(STAGED_SYM).is_some_and(|w| sha256::digest(&w) == digest) {
            marker.symbols = Some(digest);
        } else {
            let _ = files.remove(STAGED_SYM);
        }
    }
    files.write(MARKER, marker.text().as_bytes()).map_err(no_room)?;
    Ok(marker.symbols.is_some())
}

/// What fits beside the installed kernel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    WithSymbols,
    /// The kernel, not its symbol file (a help for the crash screen only).
    KernelOnly,
}

/// Make room for a staged kernel of `kernel` bytes and its symbol file of
/// `symbols` (0: none): the kernel before the installed one
/// (`PREVIOUS.EFI` and its symbols) goes when there is not room enough
/// beside it; the symbol file is left out when only the kernel fits. Not
/// even that: why, in words for the Updates page, and nothing removed.
pub fn make_room(files: &dyn Files, kernel: u64, symbols: u64) -> Result<Room, String> {
    let Some(free) = files.free_bytes() else {
        return Ok(Room::WithSymbols);
    };
    let kernel = files.allocated(kernel) + slack(files);
    let symbols = files.allocated(symbols);
    if free >= kernel + symbols {
        return Ok(Room::WithSymbols);
    }
    // What removing the kernel before the installed one gives back (none
    // if it is a link of a file that stays).
    let previous: u64 = [PREVIOUS, PREVIOUS_SYM]
        .iter()
        .filter(|&&path| !KERNEL_FILES.iter().any(|&other| other != path && files.same_data(path, other)))
        .filter_map(|&path| files.size(path))
        .map(|n| files.allocated(n))
        .sum();
    let after = free + previous;
    if after < kernel {
        return Err(no_room_text(kernel, after));
    }
    files.remove(PREVIOUS)?;
    files.remove(PREVIOUS_SYM)?;
    Ok(if after >= kernel + symbols { Room::WithSymbols } else { Room::KernelOnly })
}

/// Megabytes, for people: "17.4 MB".
fn megabytes(bytes: u64) -> String {
    let tenths = (bytes + 50_000) / 100_000;
    format!("{}.{} MB", tenths / 10, tenths % 10)
}

/// The Updates page's words when the boot partition has no room for the
/// new kernel: what is wrong and what to do, never a file system's error.
pub fn no_room_text(needed: u64, free: u64) -> String {
    format!(
        "the boot partition (the EFI system partition, where the kernel is kept) is too small: the new kernel needs {} and {} is free. Nothing was changed, and this OTW keeps working. To update, write the new release's disk image to this disk or USB stick (its boot partition has room for years of updates; it replaces what is on drive C:, so copy your files first)",
        megabytes(needed),
        megabytes(free)
    )
}

/// Remove the staging.
pub fn clean_up(files: &dyn Files) -> Result<(), String> {
    // The staged files before the marker: a cut leaves the marker, and the
    // next start finishes (or rolls back) again; the other way round it
    // would leave names nothing removes, links of the installed kernel's
    // clusters.
    files.remove(STAGED_NEW)?;
    files.remove(STAGED_SYM)?;
    files.remove(STAGED)?;
    files.remove(MARKER)?;
    files.remove(TRIAL)?;
    untangle(files).map(|_| ())
}

/// Drop `PREVIOUS.EFI` (`PREVIOUS.SYM`) when it is a second name of the
/// installed kernel's (`KERNEL.SYM`'s) clusters, the clusters kept (#1792).
/// A cut right after [`install`] linked it leaves that; the next start
/// tries the update again, and when that fails its attempts, a rollback
/// that does not untangle (OTW 0.5.0's, which cannot change) left the two
/// names: harmless to OTW, but a cross-link to fsck.fat or chkdsk, and a
/// foreign tool deleting one name would free the other's clusters. Called
/// by [`clean_up`] and at each start. Returns whether a name was dropped.
pub fn untangle(files: &dyn Files) -> Result<bool, String> {
    let mut dropped = false;
    for (second, installed) in [(PREVIOUS, BOOT_FILE), (PREVIOUS_SYM, KERNEL_SYM)] {
        if files.same_data(second, installed) {
            files.remove(second)?;
            dropped = true;
        }
    }
    Ok(dropped)
}

/// The staged symbol file, if the marker names one and it is the one
/// staged, and it is the staged kernel `kernel`'s.
fn staged_symbols(files: &dyn Files, marker: &Marker, kernel: &[u8]) -> Option<Vec<u8>> {
    files.read(STAGED_SYM).filter(|s| marker.symbols_match(s) && pairs(kernel, s))
}

/// Make `KERNEL.SYM` the installed kernel's symbol file: the staged one
/// (`staged`: a link of `STAGED.SYM`), or none (an update without one:
/// the old `KERNEL.SYM` is another kernel's). The old one goes first, so
/// that its clusters are given back (unless `PREVIOUS.SYM` is a link of
/// them); a cut in between leaves no symbol file, which [`finish`] puts
/// in place.
fn install_symbols(files: &dyn Files, staged: bool) -> Result<(), String> {
    files.remove(KERNEL_SYM)?;
    if staged {
        files.link(STAGED_SYM, KERNEL_SYM)?;
    }
    Ok(())
}

/// A start of the installed kernel (version `own`) found the staging
/// left over: an update to it was interrupted after `BOOTX64.EFI` was
/// replaced. Put its symbol file in place if that was not done, note the
/// update for the desktop, then remove the staging.
pub fn finish(files: &dyn Files, own: &str) -> Result<(), String> {
    if let Some(marker) = staged(files).filter(|m| m.version == own) {
        if let Some(installed) = files.read(BOOT_FILE).filter(|k| marker.matches(k)) {
            // KERNEL.SYM in place: the installed kernel's, and the one
            // staged (STAGED.SYM may be gone already: a cut in the
            // clean-up).
            let current = files.read(KERNEL_SYM);
            let in_place = current.as_ref().is_some_and(|s| pairs(&installed, s) && (marker.symbols.is_none() || marker.symbols_match(s)));
            if !in_place {
                match staged_symbols(files, &marker, &installed) {
                    Some(_) => install_symbols(files, true)?,
                    None if current.is_some() => files.remove(KERNEL_SYM)?,
                    None => {}
                }
            }
            if files.size(NOTICE).is_none() {
                files.write(NOTICE, Notice::Updated(own.into()).text().as_bytes())?;
            }
            let _ = failed::clear(files);
        }
    }
    clean_up(files)
}

/// The versions refused (they failed to start).
pub fn refused(files: &dyn Files) -> Vec<String> {
    let Some(bytes) = files.read(REFUSED) else {
        return Vec::new();
    };
    String::from_utf8_lossy(&bytes).lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()
}

/// The staged kernel failed to start: never offer `version` again; tell
/// the desktop; remove the staging.
pub fn roll_back(files: &dyn Files, version: &str) -> Result<(), String> {
    let mut list = refused(files);
    if !list.iter().any(|v| v == version) {
        list.push(version.into());
        let text: String = list.iter().map(|v| format!("{v}\n")).collect();
        files.write(REFUSED, text.as_bytes())?;
    }
    files.write(NOTICE, Notice::RolledBack(version.into()).text().as_bytes())?;
    clean_up(files)
}

/// What is staged, as the desktop of a kernel of version `own` sees it
/// (#2178: a desktop that took any marker for "restart to finish" said so
/// to the very kernel the marker named).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Staging {
    Nothing,
    /// Another version, for the next start.
    Waiting(String),
    /// This version, started on trial and not yet the installed kernel: it
    /// becomes that once its desktop has been up a while ([`install`]).
    OnTrial(String),
    /// This version, installed already (`BOOTX64.EFI` is the kernel
    /// staged), the staging not removed yet ([`finish`] removes it).
    Installed(String),
}

/// What is staged on `files` for a desktop of version `own`. Reads a
/// kernel only when the marker names `own` and `BOOTX64.EFI` has the
/// staged kernel's size.
pub fn staging(files: &dyn Files, own: &str) -> Staging {
    let Some(marker) = staged(files) else {
        return Staging::Nothing;
    };
    if marker.version != own {
        return Staging::Waiting(marker.version);
    }
    let installed = files.same_data(STAGED, BOOT_FILE)
        || (files.size(BOOT_FILE) == Some(marker.size) && files.read(BOOT_FILE).is_some_and(|kernel| marker.matches(&kernel)));
    if installed {
        Staging::Installed(marker.version)
    } else {
        Staging::OnTrial(marker.version)
    }
}

/// A start of kernel `own` whose boot path did nothing about the staging
/// found a kernel of another version staged: the boot path never tried
/// it (the firmware did not read the marker, or could not count the
/// attempt, which comes first). Every start would do the same and the
/// desktop say "restart to finish" for ever (#2178), so it is refused as
/// one that did not start, with the reason for the desktop. Returns the
/// version refused.
pub fn refuse_untried(files: &dyn Files, own: &str) -> Result<Option<String>, String> {
    let Some(marker) = staged(files).filter(|m| m.version != own) else {
        return Ok(None);
    };
    let mut list = refused(files);
    if !list.iter().any(|v| v == &marker.version) {
        list.push(marker.version.clone());
        let text: String = list.iter().map(|v| format!("{v}\n")).collect();
        files.write(REFUSED, text.as_bytes())?;
    }
    files.write(NOTICE, Notice::NotTried(marker.version.clone()).text().as_bytes())?;
    clean_up(files)?;
    Ok(Some(marker.version))
}

/// This kernel, version `own`, was started on trial and reached its
/// desktop: make it the one the firmware boots, the old one kept as
/// `PREVIOUS.EFI`. Nothing is copied (#1782): `PREVIOUS.EFI` becomes a
/// second name of the old kernel's clusters, then `BOOTX64.EFI`'s entry
/// is pointed at the staged kernel's, in one directory write; so it needs
/// no free space, and a cut at any step leaves either kernel whole in
/// `BOOTX64.EFI`.
pub fn install(files: &dyn Files, own: &str) -> Result<(), String> {
    install_steps(files, own).map_err(|(_, why)| why)
}

/// [`install`], and when it fails, why kept for the desktop (#2189):
/// written to [`failed::FILE`] when the boot partition takes it, and
/// returned (for the kernel to keep in memory as well:
/// [`failed::remember`]).
pub fn install_or_record(files: &dyn Files, own: &str) -> Result<(), failed::Failed> {
    let Err((step, why)) = install_steps(files, own) else {
        return Ok(());
    };
    let record = failed::Failed::new(own, step, &why, files.free_bytes());
    let _ = failed::record(files, &record);
    Err(record)
}

/// Why a staged kernel of `size` bytes is not the one its marker (of
/// `expected` bytes) names, in words.
pub fn checksum_mismatch(size: u64, expected: u64) -> String {
    let what = if size == expected { String::from("its SHA-256 is not the one in EFI\\OTW\\STAGED.TXT") } else { format!("it is {size} bytes, EFI\\OTW\\STAGED.TXT says {expected}") };
    format!("{what} (it was changed or damaged on the boot partition)")
}

/// [`install`], each failure with the step it is of.
fn install_steps(files: &dyn Files, own: &str) -> Result<(), (failed::Step, String)> {
    use failed::Step;
    let at = |step: Step| move |why: String| (step, why);
    let marker = staged(files).ok_or_else(|| (Step::Marker, String::from(if files.size(MARKER).is_some() { "it is not a marker OTW understands" } else { "nothing is staged" })))?;
    if marker.version != own {
        return Err((Step::Marker, format!("the staged kernel is {}, this is {own}", marker.version)));
    }
    let new = files.read(STAGED).ok_or((Step::Staged, String::from("the file is missing or cannot be read")))?;
    if !marker.matches(&new) {
        return Err((Step::Check, checksum_mismatch(new.len() as u64, marker.size)));
    }
    let symbols = staged_symbols(files, &marker, &new).is_some();
    if let Some(old) = files.read(BOOT_FILE).filter(|old| !marker.matches(old)) {
        // The kernel before the old one goes (its clusters back, unless
        // PREVIOUS.EFI is a link of the old one's already: a cut).
        files.remove(PREVIOUS).map_err(at(Step::Previous))?;
        files.link(BOOT_FILE, PREVIOUS).map_err(at(Step::Previous))?;
        // The old kernel's names go with it; a KERNEL.SYM of yet another
        // kernel goes nowhere.
        files.remove(PREVIOUS_SYM).map_err(at(Step::Previous))?;
        if files.read(KERNEL_SYM).is_some_and(|s| pairs(&old, &s)) {
            files.link(KERNEL_SYM, PREVIOUS_SYM).map_err(at(Step::Previous))?;
        }
    }
    // The old kernel's clusters are PREVIOUS.EFI's now: pointing
    // BOOTX64.EFI at the new one's gives none back.
    files.link(STAGED, BOOT_FILE).map_err(at(Step::Install))?;
    if !files.read(BOOT_FILE).is_some_and(|written| marker.matches(&written)) {
        return Err((Step::ReadBack, String::from("the new kernel did not read back as written")));
    }
    install_symbols(files, symbols).map_err(at(Step::Symbols))?;
    files.write(NOTICE, Notice::Updated(own.into()).text().as_bytes()).map_err(at(Step::Confirm))?;
    // Installed: why an earlier start could not is past.
    let _ = failed::clear(files);
    clean_up(files).map_err(at(Step::CleanUp))
}

/// What the next desktop says about an update, once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// OTW was updated to this version.
    Updated(String),
    /// This version did not start, and OTW went back.
    RolledBack(String),
    /// This version was staged, but no start tried it ([`refuse_untried`]).
    NotTried(String),
}

impl Notice {
    pub fn text(&self) -> String {
        match self {
            Self::Updated(v) => format!("updated={v}\n"),
            Self::RolledBack(v) => format!("rolledback={v}\n"),
            Self::NotTried(v) => format!("nottried={v}\n"),
        }
    }

    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let text = core::str::from_utf8(bytes).ok()?.trim();
        if let Some(v) = text.strip_prefix("updated=") {
            return Some(Self::Updated(v.trim().into()));
        }
        if let Some(v) = text.strip_prefix("nottried=") {
            return Some(Self::NotTried(v.trim().into()));
        }
        text.strip_prefix("rolledback=").map(|v| Self::RolledBack(v.trim().into()))
    }

    /// The notice for a desktop of version `own`, taken (shown once). An
    /// "updated" notice is for that version only.
    pub fn take(files: &dyn Files, own: &str) -> Option<Self> {
        let notice = Self::parse(&files.read(NOTICE)?);
        match &notice {
            Some(Self::Updated(v)) if v != own => None,
            _ => {
                let _ = files.remove(NOTICE);
                notice
            }
        }
    }
}

#[cfg(test)]
#[path = "boot_power_tests.rs"]
mod power_tests;

#[cfg(test)]
#[path = "boot_staging_tests.rs"]
mod staging_tests;

#[cfg(test)]
pub(crate) mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use alloc::rc::Rc;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// Files in memory; `fail_writes_to` makes writes to that path fail.
    /// A link is a second name of the same data (one `Rc`), counted once
    /// against `capacity` (None: no limit), in 512-byte clusters.
    #[derive(Default)]
    pub struct Memory {
        pub files: RefCell<HashMap<String, Rc<Vec<u8>>>>,
        pub fail_writes_to: Option<&'static str>,
        pub capacity: Option<u64>,
    }

    impl Memory {
        pub fn with(files: &[(&str, &[u8])]) -> Self {
            let memory = Self::default();
            for (path, bytes) in files {
                memory.files.borrow_mut().insert(path.to_string(), Rc::new(bytes.to_vec()));
            }
            memory
        }

        pub fn has(&self, path: &str) -> bool {
            self.files.borrow().contains_key(path)
        }

        pub fn get(&self, path: &str) -> Option<Vec<u8>> {
            self.files.borrow().get(path).map(|data| data.to_vec())
        }

        /// What the files take, each piece of data once.
        pub fn used(&self) -> u64 {
            let files = self.files.borrow();
            let mut seen: Vec<*const Vec<u8>> = Vec::new();
            let mut used = 0;
            for data in files.values() {
                if !seen.contains(&Rc::as_ptr(data)) {
                    seen.push(Rc::as_ptr(data));
                    used += self.allocated(data.len() as u64);
                }
            }
            used
        }
    }

    impl Files for Memory {
        fn read(&self, path: &str) -> Option<Vec<u8>> {
            self.get(path)
        }
        fn write(&self, path: &str, data: &[u8]) -> Result<(), String> {
            if self.fail_writes_to == Some(path) {
                return Err(format!("{path}: no room"));
            }
            // A copy beside the old contents, as FAT32 writes one.
            if self.capacity.is_some_and(|capacity| self.used() + self.allocated(data.len() as u64) > capacity) {
                return Err(format!("{path}: Full"));
            }
            self.files.borrow_mut().insert(path.into(), Rc::new(data.to_vec()));
            Ok(())
        }
        fn rename(&self, from: &str, to: &str) -> Result<(), String> {
            let mut files = self.files.borrow_mut();
            if files.contains_key(to) {
                return Err(format!("{to} exists"));
            }
            let data = files.remove(from).ok_or(format!("no {from}"))?;
            files.insert(to.into(), data);
            Ok(())
        }
        fn remove(&self, path: &str) -> Result<(), String> {
            self.files.borrow_mut().remove(path);
            Ok(())
        }
        fn link(&self, from: &str, to: &str) -> Result<(), String> {
            if self.fail_writes_to == Some(to) {
                return Err(format!("{to}: cut"));
            }
            let mut files = self.files.borrow_mut();
            let data = files.get(from).cloned().ok_or(format!("no {from}"))?;
            files.insert(to.into(), data);
            Ok(())
        }
        fn make_dir(&self, _: &str) {}
        fn free_bytes(&self) -> Option<u64> {
            self.capacity.map(|capacity| capacity.saturating_sub(self.used()))
        }
        fn allocated(&self, len: u64) -> u64 {
            len.div_ceil(512) * 512
        }
        fn size(&self, path: &str) -> Option<u64> {
            self.files.borrow().get(path).map(|data| data.len() as u64)
        }
        fn same_data(&self, a: &str, b: &str) -> bool {
            let files = self.files.borrow();
            matches!((files.get(a), files.get(b)), (Some(x), Some(y)) if Rc::ptr_eq(x, y) && !x.is_empty())
        }
    }

    const OLD: &[u8] = b"old kernel";
    const NEW: &[u8] = b"new kernel, version 0.2.0";

    #[test]
    fn markers_and_attempts_round_trip() {
        let marker = Marker::of("0.2.0", NEW);
        assert_eq!(Marker::parse(marker.text().as_bytes()), Some(marker.clone()));
        assert!(marker.matches(NEW));
        assert!(!marker.matches(OLD));
        assert_eq!(Marker::parse(b"version=0.2.0\nsize=x\nsha256=00\n"), None);
        assert_eq!(Marker::parse(b"garbage"), None);
        // Read without allocating, as the boot path does.
        let text = marker.text();
        let borrowed = MarkerRef::parse(text.as_bytes()).unwrap();
        assert_eq!((borrowed.version, borrowed.size, borrowed.sha256), ("0.2.0", marker.size, marker.sha256));
        assert!(borrowed.matches(NEW) && !borrowed.matches(OLD));
        assert_eq!(MarkerRef::parse(b"version=../x\nsize=1\nsha256=00\n"), None);
        for n in 0..=9 {
            assert_eq!(parse_attempts(&attempts_text(n)), n);
            assert_eq!(attempts_text(n).len(), 11);
        }
        assert_eq!(parse_attempts(b""), 0);
        assert_eq!(parse_attempts(b"nonsense"), 0);
    }

    #[test]
    fn a_development_build_can_be_staged_installed_and_refused() {
        // Issue #1088: a version with build metadata ('+') is a version.
        let dev = "0.4.0+dev.15.gabc1234";
        let esp = Memory::with(&[(BOOT_FILE, OLD)]);
        stage(&esp, NEW, dev).unwrap();
        let text = esp.files.borrow()[MARKER].clone();
        let borrowed = MarkerRef::parse(&text).unwrap();
        assert_eq!(borrowed.version, dev);
        assert_eq!(staged(&esp).unwrap().version, dev);
        // The kernel installed tries it; once it runs, it is itself.
        assert_eq!(decide("0.4.0", false, Some(borrowed.version), 0), Decision::Try { attempts: 1 });
        assert_eq!(decide(dev, false, Some(borrowed.version), 1), Decision::CleanUp);
        install(&esp, dev).unwrap();
        assert_eq!(Notice::parse(&esp.files.borrow()[NOTICE]), Some(Notice::Updated(dev.into())));
        stage(&esp, NEW, "0.5.0+dev.1.g0123456").unwrap();
        roll_back(&esp, "0.5.0+dev.1.g0123456").unwrap();
        assert_eq!(refused(&esp), vec![String::from("0.5.0+dev.1.g0123456")]);
    }

    #[test]
    fn a_version_unsafe_in_the_marker_is_neither_staged_nor_read() {
        for bad in ["", "../x", "0.1/x", "0.1\\x", "0.1 x", "0.1=x", "0.1\nsize=1", "0.1+", "0.1+a+b", &"1".repeat(65)] {
            let esp = Memory::with(&[(BOOT_FILE, OLD)]);
            assert!(stage(&esp, NEW, bad).is_err(), "{bad:?}");
            assert!(!esp.has(MARKER) && !esp.has(STAGED), "{bad:?}");
            let text = format!("version={bad}\nsize=1\nsha256={}\n", sha256::hex(&[0; 32]));
            assert!(MarkerRef::parse(text.as_bytes()).is_none_or(|m| m.version != bad), "{bad:?}");
        }
        // Read back, a field that is not a safe version is refused.
        let zeros = sha256::hex(&[0; 32]);
        for bad in ["0.1+", "../x", "0.1 x", "0.1+a+b", "0.1/x"] {
            assert_eq!(MarkerRef::parse(format!("version={bad}\nsize=1\nsha256={zeros}\n").as_bytes()), None, "{bad:?}");
        }
    }

    #[test]
    fn the_longest_marker_fits_the_boot_paths_256_bytes() {
        let version = format!("1.2.3+dev.{}", "9".repeat(crate::update::version::MAX_VERSION - 10));
        assert_eq!(version.len(), crate::update::version::MAX_VERSION);
        let mut marker = Marker { version: version.clone(), size: u64::MAX, sha256: [0xFF; 32], symbols: Some([0xEE; 32]) };
        let text = marker.text();
        assert!(text.len() <= 256, "{}", text.len());
        let borrowed = MarkerRef::parse(text.as_bytes()).unwrap();
        assert_eq!((borrowed.version, borrowed.size), (version.as_str(), u64::MAX));
        assert_eq!(Marker::parse(text.as_bytes()), Some(marker.clone()));
        // One byte longer is refused, by staging and by reading.
        marker.version.push('9');
        assert_eq!(MarkerRef::parse(marker.text().as_bytes()), None);
        assert!(stage(&Memory::default(), NEW, &marker.version).is_err());
    }

    #[test]
    fn decisions_at_each_start() {
        let marker = "0.2.0";
        // Nothing staged.
        assert_eq!(decide("0.1.0", false, None, 0), Decision::Boot);
        // Staged: tried, counting each attempt, up to the limit.
        assert_eq!(decide("0.1.0", false, Some(marker), 0), Decision::Try { attempts: 1 });
        assert_eq!(decide("0.1.0", false, Some(marker), 2), Decision::Try { attempts: 3 });
        assert_eq!(decide("0.1.0", false, Some(marker), MAX_ATTEMPTS), Decision::RollBack);
        assert_eq!(decide("0.1.0", false, Some(marker), 7), Decision::RollBack);
        // The kernel on trial does nothing before it is up.
        assert_eq!(decide("0.2.0", true, Some(marker), 1), Decision::Boot);
        // The staged kernel booting as installed: what is left is removed.
        assert_eq!(decide("0.2.0", false, Some(marker), 1), Decision::CleanUp);
        // Attempts left over without a staged kernel.
        assert_eq!(decide("0.1.0", false, None, 2), Decision::CleanUp);
    }

    #[test]
    fn staging_writes_the_kernel_then_its_marker() {
        let esp = Memory::with(&[(BOOT_FILE, OLD), (TRIAL, b"attempts=2\n")]);
        stage(&esp, NEW, "0.2.0").unwrap();
        assert_eq!(esp.get(STAGED).as_deref(), Some(NEW));
        assert!(!esp.has(STAGED_NEW) && !esp.has(TRIAL));
        assert_eq!(staged(&esp), Some(Marker::of("0.2.0", NEW)));
        // Staging again (a newer release) replaces it.
        stage(&esp, b"newer", "0.3.0").unwrap();
        assert_eq!(staged(&esp).unwrap().version, "0.3.0");
        assert_eq!(esp.get(STAGED).as_deref(), Some(&b"newer"[..]));
        assert_eq!(esp.get(BOOT_FILE).as_deref(), Some(OLD));
    }

    #[test]
    fn a_failed_staging_leaves_nothing_staged() {
        let esp = Memory { fail_writes_to: Some(STAGED_NEW), ..Memory::with(&[(BOOT_FILE, OLD)]) };
        assert!(stage(&esp, NEW, "0.2.0").is_err());
        assert_eq!(staged(&esp), None);
        let esp = Memory { fail_writes_to: Some(MARKER), ..Memory::with(&[(BOOT_FILE, OLD)]) };
        assert!(stage(&esp, NEW, "0.2.0").is_err());
        assert_eq!(staged(&esp), None, "no marker, nothing staged (the file alone is ignored)");
        assert_eq!(decide("0.1.0", false, staged(&esp).as_ref().map(|m| m.version.as_str()), 0), Decision::Boot);
    }

    #[test]
    fn installing_keeps_the_previous_kernel_and_notes_it() {
        let esp = Memory::with(&[(BOOT_FILE, OLD)]);
        stage(&esp, NEW, "0.2.0").unwrap();
        esp.write(TRIAL, &attempts_text(1)).unwrap();
        // Not the staged version: nothing happens.
        assert!(install(&esp, "0.1.0").is_err());
        assert_eq!(esp.get(BOOT_FILE).as_deref(), Some(OLD));
        install(&esp, "0.2.0").unwrap();
        assert_eq!(esp.get(BOOT_FILE).as_deref(), Some(NEW));
        assert_eq!(esp.get(PREVIOUS).as_deref(), Some(OLD));
        for gone in [STAGED, MARKER, TRIAL] {
            assert!(!esp.has(gone), "{gone}");
        }
        assert_eq!(Notice::take(&esp, "0.2.0"), Some(Notice::Updated("0.2.0".into())));
        // Once.
        assert_eq!(Notice::take(&esp, "0.2.0"), None);
    }

    #[test]
    fn a_changed_staged_kernel_is_not_installed() {
        let esp = Memory::with(&[(BOOT_FILE, OLD)]);
        stage(&esp, NEW, "0.2.0").unwrap();
        esp.files.borrow_mut().insert(STAGED.into(), Rc::new(b"new kernel, version 0.2.1".to_vec()));
        assert!(install(&esp, "0.2.0").is_err());
        assert_eq!(esp.get(BOOT_FILE).as_deref(), Some(OLD));
    }

    #[test]
    fn installing_again_after_a_cut_is_harmless() {
        // The power went after BOOTX64.EFI was replaced, before the staging
        // was removed: the next start (the new kernel) cleans up.
        let esp = Memory::with(&[(BOOT_FILE, NEW)]);
        stage(&esp, NEW, "0.2.0").unwrap();
        assert_eq!(decide("0.2.0", false, staged(&esp).as_ref().map(|m| m.version.as_str()), 1), Decision::CleanUp);
        // Installing it again keeps no copy of itself as the previous one.
        esp.write(PREVIOUS, OLD).unwrap();
        install(&esp, "0.2.0").unwrap();
        assert_eq!(esp.get(PREVIOUS).as_deref(), Some(OLD));
    }

    #[test]
    fn rolling_back_refuses_the_version_once_and_tells_the_desktop() {
        let esp = Memory::with(&[(BOOT_FILE, OLD)]);
        stage(&esp, NEW, "0.2.0").unwrap();
        esp.write(TRIAL, &attempts_text(MAX_ATTEMPTS)).unwrap();
        roll_back(&esp, "0.2.0").unwrap();
        roll_back(&esp, "0.2.0").unwrap();
        assert_eq!(refused(&esp), vec![String::from("0.2.0")]);
        assert_eq!(esp.get(BOOT_FILE).as_deref(), Some(OLD));
        assert_eq!(staged(&esp), None);
        assert!(!esp.has(TRIAL) && !esp.has(STAGED));
        // The old kernel's desktop is told.
        assert_eq!(Notice::take(&esp, "0.1.0"), Some(Notice::RolledBack("0.2.0".into())));
    }

    #[test]
    fn an_updated_notice_waits_for_its_version() {
        let esp = Memory::with(&[(NOTICE, b"updated=0.2.0\n")]);
        assert_eq!(Notice::take(&esp, "0.1.0"), None);
        assert!(esp.has(NOTICE));
        assert_eq!(Notice::take(&esp, "0.2.0"), Some(Notice::Updated("0.2.0".into())));
        assert_eq!(Notice::parse(b"what"), None);
    }

    #[test]
    fn the_whole_cycle_on_fat32() {
        let fs = crate::fat32::Fat32FileSystem::from_volume(std::sync::Arc::new(crate::fat32::MemoryVolume::new(crate::fat32::tests::test_image()))).unwrap();
        fs.create_dir("EFI").unwrap();
        fs.create_dir("EFI/BOOT").unwrap();
        fs.write_file(BOOT_FILE, OLD).unwrap();
        stage(&fs, NEW, "0.2.0").unwrap();
        let marker = staged(&fs).unwrap();
        assert_eq!(decide("0.1.0", false, Some(marker.version.as_str()), 0), Decision::Try { attempts: 1 });
        fs.write_file(TRIAL, &attempts_text(1)).unwrap();
        install(&fs, "0.2.0").unwrap();
        assert_eq!(fs.read_file(BOOT_FILE).unwrap(), NEW);
        assert_eq!(fs.read_file(PREVIOUS).unwrap(), OLD);
        assert_eq!(staged(&fs), None);
        assert!(fs.read_file(STAGED).is_err() && fs.read_file(TRIAL).is_err());
        assert_eq!(Notice::take(&fs, "0.2.0"), Some(Notice::Updated("0.2.0".into())));
    }

    /// A PE image of build `timestamp` (what [`pe_timestamp`] reads), and
    /// `tag` to tell images apart.
    pub(crate) fn kernel(timestamp: u32, tag: &[u8]) -> Vec<u8> {
        let mut image = vec![0u8; 0x60];
        image[..2].copy_from_slice(b"MZ");
        image[0x3C..0x40].copy_from_slice(&0x40u32.to_le_bytes());
        image[0x40..0x44].copy_from_slice(b"PE\0\0");
        image[0x48..0x4C].copy_from_slice(&timestamp.to_le_bytes());
        image.extend_from_slice(tag);
        image
    }

    /// A symbol file of build `timestamp`.
    pub(crate) fn symbols(timestamp: u32) -> Vec<u8> {
        format!("OTW-SYMBOLS {timestamp:08x}\n1000 efi_main\n2000 otw_baremetal::fatal\n").into_bytes()
    }

    #[test]
    fn a_symbol_file_pairs_with_the_kernel_of_its_timestamp() {
        let k = kernel(0x12CE_A600, b"k");
        assert_eq!(pe_timestamp(&k), Some(0x12CE_A600));
        assert_eq!(symbols_timestamp(&symbols(0x12CE_A600)), Some(0x12CE_A600));
        assert!(pairs(&k, &symbols(0x12CE_A600)));
        assert!(!pairs(&k, &symbols(0x12CE_A601)));
        assert!(!pairs(OLD, &symbols(0)), "not a PE image");
        assert!(!pairs(&k, b"not a symbol file"));
        assert_eq!(pe_timestamp(b"MZ"), None);
        let mut bad = k.clone();
        bad[0x40] = b'X';
        assert_eq!(pe_timestamp(&bad), None);
    }

    #[test]
    fn a_marker_names_the_staged_symbols_after_the_kernel_s_fields() {
        let new = kernel(2, b"new");
        let mut marker = Marker::of("10.100.1000-rc.10.dev.15", &new);
        marker.symbols = Some(sha256::digest(&symbols(2)));
        let text = marker.text();
        assert_eq!(Marker::parse(text.as_bytes()), Some(marker.clone()));
        assert!(marker.symbols_match(&symbols(2)) && !marker.symbols_match(&symbols(3)));
        // The boot path reads markers in 256 bytes, without allocating: the
        // kernel's fields come first and all of it fits.
        assert!(text.len() <= 256, "{}", text.len());
        assert!(text.find("symbols=").unwrap() > text.find("sha256=").unwrap());
        let borrowed = MarkerRef::parse(text.as_bytes()).unwrap();
        assert!(borrowed.matches(&new));
        // A marker an older OTW wrote has no symbols.
        let old_style = Marker::of("0.2.0", &new).text();
        assert!(!old_style.contains("symbols="));
        assert_eq!(Marker::parse(old_style.as_bytes()).unwrap().symbols, None);
    }

    #[test]
    fn staging_keeps_the_kernel_s_symbols_beside_it() {
        let new = kernel(2, b"new");
        let esp = Memory::with(&[(BOOT_FILE, &kernel(1, b"old")), (STAGED_SYM, b"an earlier staging's")]);
        assert_eq!(stage_with_symbols(&esp, &new, Some(&symbols(2)), "0.2.0"), Ok(true));
        assert_eq!(esp.get(STAGED_SYM), Some(symbols(2)));
        assert!(staged(&esp).unwrap().symbols_match(&symbols(2)));
        // Another build's symbol file is left out; the kernel is staged.
        assert_eq!(stage_with_symbols(&esp, &new, Some(&symbols(9)), "0.2.0"), Ok(false));
        assert!(!esp.has(STAGED_SYM));
        assert_eq!(staged(&esp).unwrap().symbols, None);
        assert_eq!(esp.get(STAGED), Some(new.clone()));
        // A symbol file that cannot be written: the kernel is staged without it.
        let esp = Memory { fail_writes_to: Some(STAGED_SYM), ..Memory::with(&[(BOOT_FILE, &kernel(1, b"old"))]) };
        assert_eq!(stage_with_symbols(&esp, &new, Some(&symbols(2)), "0.2.0"), Ok(false));
        assert_eq!(staged(&esp).unwrap().symbols, None);
        // Cleaning up takes the staged symbols too.
        let esp = Memory::with(&[(BOOT_FILE, &kernel(1, b"old"))]);
        stage_with_symbols(&esp, &new, Some(&symbols(2)), "0.2.0").unwrap();
        clean_up(&esp).unwrap();
        assert!(!esp.has(STAGED_SYM) && !esp.has(MARKER));
    }

    #[test]
    fn installing_moves_each_kernel_s_symbols_with_it() {
        let (old, new) = (kernel(1, b"old"), kernel(2, b"new"));
        let esp = Memory::with(&[(BOOT_FILE, &old), (KERNEL_SYM, &symbols(1)), (PREVIOUS_SYM, &symbols(0))]);
        stage_with_symbols(&esp, &new, Some(&symbols(2)), "0.2.0").unwrap();
        install(&esp, "0.2.0").unwrap();
        assert_eq!(esp.get(BOOT_FILE), Some(new.clone()));
        assert_eq!(esp.get(KERNEL_SYM), Some(symbols(2)));
        assert_eq!(esp.get(PREVIOUS), Some(old.clone()));
        assert_eq!(esp.get(PREVIOUS_SYM), Some(symbols(1)), "the previous kernel keeps its own names");
        assert!(!esp.has(STAGED_SYM));
    }

    #[test]
    fn an_update_without_symbols_leaves_no_other_kernel_s_symbols_as_its_own() {
        // A release from before #486, or staged by an OTW from before it.
        let (old, new) = (kernel(1, b"old"), kernel(2, b"new"));
        let esp = Memory::with(&[(BOOT_FILE, &old), (KERNEL_SYM, &symbols(1))]);
        stage(&esp, &new, "0.2.0").unwrap();
        assert_eq!(staged(&esp).unwrap().symbols, None);
        install(&esp, "0.2.0").unwrap();
        assert_eq!(esp.get(BOOT_FILE), Some(new.clone()));
        assert!(!esp.has(KERNEL_SYM), "the old kernel's names are not the new one's");
        assert_eq!(esp.get(PREVIOUS_SYM), Some(symbols(1)));
        // A KERNEL.SYM that was not even the old kernel's goes nowhere.
        let esp = Memory::with(&[(BOOT_FILE, &old), (KERNEL_SYM, &symbols(7)), (PREVIOUS_SYM, &symbols(0))]);
        stage(&esp, &new, "0.2.0").unwrap();
        install(&esp, "0.2.0").unwrap();
        assert!(!esp.has(KERNEL_SYM) && !esp.has(PREVIOUS_SYM));
    }

    #[test]
    fn a_changed_staged_symbol_file_is_not_installed() {
        let (old, new) = (kernel(1, b"old"), kernel(2, b"new"));
        let esp = Memory::with(&[(BOOT_FILE, &old), (KERNEL_SYM, &symbols(1))]);
        stage_with_symbols(&esp, &new, Some(&symbols(2)), "0.2.0").unwrap();
        // Same build, other names: not the file checked against the release.
        esp.files.borrow_mut().insert(STAGED_SYM.into(), Rc::new(b"OTW-SYMBOLS 00000002\n1000 evil\n".to_vec()));
        install(&esp, "0.2.0").unwrap();
        assert_eq!(esp.get(BOOT_FILE), Some(new.clone()), "the kernel is still installed");
        assert!(!esp.has(KERNEL_SYM));
    }

    #[test]
    fn a_cut_between_the_kernel_and_its_symbols_is_finished_at_the_next_start() {
        let (old, new) = (kernel(1, b"old"), kernel(2, b"new"));
        let esp = Memory { fail_writes_to: Some(KERNEL_SYM), ..Memory::with(&[(BOOT_FILE, &old), (KERNEL_SYM, &symbols(1))]) };
        stage_with_symbols(&esp, &new, Some(&symbols(2)), "0.2.0").unwrap();
        // The power goes after BOOTX64.EFI was written.
        assert!(install(&esp, "0.2.0").is_err());
        assert_eq!(esp.get(BOOT_FILE), Some(new.clone()));
        // No symbol file of another kernel is left as the new one's.
        assert!(esp.get(KERNEL_SYM).is_none_or(|s| !pairs(&new, &s)));
        // The next start is the new kernel's, the staging still there.
        assert_eq!(decide("0.2.0", false, staged(&esp).as_ref().map(|m| m.version.as_str()), 1), Decision::CleanUp);
        let esp = Memory { fail_writes_to: None, files: esp.files, capacity: None };
        finish(&esp, "0.2.0").unwrap();
        assert_eq!(esp.get(KERNEL_SYM), Some(symbols(2)));
        assert_eq!(esp.get(PREVIOUS_SYM), Some(symbols(1)));
        assert!(!esp.has(STAGED_SYM) && !esp.has(MARKER) && !esp.has(STAGED));
        // Finishing again, or with nothing staged, changes nothing.
        finish(&esp, "0.2.0").unwrap();
        assert_eq!(esp.get(KERNEL_SYM), Some(symbols(2)));
    }

    #[test]
    fn finishing_another_version_s_staging_only_cleans_up() {
        let (old, new) = (kernel(1, b"old"), kernel(2, b"new"));
        let esp = Memory::with(&[(BOOT_FILE, &old), (KERNEL_SYM, &symbols(1))]);
        stage_with_symbols(&esp, &new, Some(&symbols(2)), "0.2.0").unwrap();
        finish(&esp, "0.1.0").unwrap();
        assert_eq!(esp.get(KERNEL_SYM), Some(symbols(1)));
        assert!(!esp.has(STAGED_SYM) && !esp.has(MARKER));
    }

    #[test]
    fn rolling_back_takes_the_staged_symbols_and_keeps_the_installed_ones() {
        let (old, new) = (kernel(1, b"old"), kernel(2, b"new"));
        let esp = Memory::with(&[(BOOT_FILE, &old), (KERNEL_SYM, &symbols(1))]);
        stage_with_symbols(&esp, &new, Some(&symbols(2)), "0.2.0").unwrap();
        roll_back(&esp, "0.2.0").unwrap();
        assert_eq!(esp.get(KERNEL_SYM), Some(symbols(1)));
        assert!(!esp.has(STAGED_SYM));
    }

    #[test]
    fn the_whole_cycle_with_symbols_on_fat32() {
        let fs = crate::fat32::Fat32FileSystem::from_volume(std::sync::Arc::new(crate::fat32::MemoryVolume::new(crate::fat32::tests::test_image()))).unwrap();
        let (old, new) = (kernel(1, b"old"), kernel(2, b"new"));
        fs.create_dir("EFI").unwrap();
        fs.create_dir("EFI/BOOT").unwrap();
        fs.create_dir("EFI/OTW").unwrap();
        fs.write_file(BOOT_FILE, &old).unwrap();
        fs.write_file(KERNEL_SYM, &symbols(1)).unwrap();
        assert_eq!(stage_with_symbols(&fs, &new, Some(&symbols(2)), "0.2.0"), Ok(true));
        fs.write_file(TRIAL, &attempts_text(1)).unwrap();
        install(&fs, "0.2.0").unwrap();
        assert_eq!(fs.read_file(BOOT_FILE).unwrap(), new);
        assert_eq!(fs.read_file(KERNEL_SYM).unwrap(), symbols(2));
        assert_eq!(fs.read_file(PREVIOUS).unwrap(), old);
        assert_eq!(fs.read_file(PREVIOUS_SYM).unwrap(), symbols(1));
        assert!(fs.read_file(STAGED_SYM).is_err());
    }

    #[test]
    fn staging_makes_room_by_the_kernel_before_and_else_says_what_to_do() {
        let (old, new) = (kernel(1, &[1; 3000]), kernel(2, &[2; 3000]));
        let room = |capacity: u64| Memory {
            capacity: Some(capacity),
            ..Memory::with(&[(BOOT_FILE, &old), (KERNEL_SYM, &symbols(1)), (PREVIOUS, &kernel(0, &[0; 3000])), (PREVIOUS_SYM, &symbols(0))])
        };
        // Room for all of it: the kernel before stays.
        let esp = room(1 << 20);
        assert_eq!(stage_with_symbols(&esp, &new, Some(&symbols(2)), "0.2.0"), Ok(true));
        assert!(esp.has(PREVIOUS));
        // Room only without it: it goes, the new kernel and its symbols come.
        let previous = esp.allocated(esp.size(PREVIOUS).unwrap()) + esp.allocated(esp.size(PREVIOUS_SYM).unwrap());
        let needed = esp.allocated(new.len() as u64) + slack(&esp) + esp.allocated(symbols(2).len() as u64);
        let esp = room(room(0).used() - previous + needed + 1024);
        assert_eq!(stage_with_symbols(&esp, &new, Some(&symbols(2)), "0.2.0"), Ok(true));
        assert!(!esp.has(PREVIOUS) && !esp.has(PREVIOUS_SYM));
        install(&esp, "0.2.0").unwrap();
        assert_eq!(esp.get(BOOT_FILE), Some(new.clone()));
        // No room even so: nothing removed, and words for the page.
        let esp = room(8192);
        esp.files.borrow_mut().clear();
        esp.files.borrow_mut().insert(BOOT_FILE.into(), Rc::new(old.clone()));
        let why = stage_with_symbols(&esp, &new, None, "0.2.0").unwrap_err();
        assert!(why.starts_with("the boot partition") && why.contains("write the new release's disk image"), "{why}");
        assert_eq!(why, no_room_text(esp.allocated(new.len() as u64) + slack(&esp), 8192 - esp.used()));
        assert!(!why.contains("Full"), "{why}");
        assert_eq!(esp.get(BOOT_FILE), Some(old.clone()));
        assert_eq!(staged(&esp), None);
    }

    #[test]
    fn a_link_shares_and_a_removal_keeps_what_another_name_has() {
        let esp = Memory::with(&[(BOOT_FILE, OLD), (STAGED, NEW)]);
        esp.link(BOOT_FILE, PREVIOUS).unwrap();
        esp.link(STAGED, BOOT_FILE).unwrap();
        assert!(esp.same_data(BOOT_FILE, STAGED) && !esp.same_data(BOOT_FILE, PREVIOUS));
        assert_eq!(esp.used(), 1024, "two pieces of data, one cluster each");
        esp.remove(STAGED).unwrap();
        assert_eq!(esp.get(BOOT_FILE).as_deref(), Some(NEW));
        assert_eq!(megabytes(17_387_008), "17.4 MB");
        assert_eq!(megabytes(0), "0.0 MB");
    }

    #[test]
    fn boot_file_matches_target_architecture() {
        assert_eq!(boot_file_for_arch("aarch64"), "EFI/BOOT/BOOTAA64.EFI");
        assert_eq!(boot_file_for_arch("x86_64"), "EFI/BOOT/BOOTX64.EFI");
    }
}
