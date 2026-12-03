//! The kernel's update across restarts, kept on the EFI system partition
//! (ESP) the kernel boots from. The machine must stay bootable at every
//! step, so the kernel that boots (`EFI\BOOT\BOOTX64.EFI`) is replaced only
//! once the new one has shown it reaches the desktop:
//!
//! 1. **Staged** (the shell, an administrator agreeing): the new kernel,
//!    its signature and SHA-256 checked, is written as `EFI\OTW\STAGED.NEW`,
//!    read back and checked, renamed `STAGED.EFI`; then its marker
//!    `STAGED.TXT` (version, size, SHA-256) is written. The marker is what
//!    makes it staged: without it a `STAGED.EFI` is ignored.
//! 2. **Tried** (the next start, before ExitBootServices): the installed
//!    kernel counts the attempt in `TRIAL.TXT` *first*, then checks
//!    `STAGED.EFI` against the marker and starts it (UEFI LoadImage and
//!    StartImage), telling it it is on trial (its load options).
//! 3. **Installed** (the new kernel, once its desktop is up): the old
//!    `BOOTX64.EFI` is kept as `EFI\OTW\PREVIOUS.EFI`, the new one replaces
//!    `BOOTX64.EFI`, "updated" is noted for the desktop (`NOTICE.TXT`) and
//!    the staging is removed.
//! 4. **Rolled back**: when a start finds the attempts used up
//!    ([`MAX_ATTEMPTS`]: the new kernel never reached its desktop, or could
//!    not even be started), the installed kernel — which never stopped
//!    being `BOOTX64.EFI` — refuses that version from then on
//!    (`REFUSED.TXT`), notes it for the desktop and removes the staging. A
//!    kernel on trial that stops (a blue screen) restarts the machine
//!    after a few seconds, so this happens on its own.
//!
//! Files are replaced with [`Files::write`]: on OTW's FAT32 that writes
//! the new contents to free clusters and then switches the directory entry
//! to them in one sector write, so a power cut leaves the old file or the
//! new one, never neither (renaming over a file would remove the old
//! name first). New files are written under a temporary name and renamed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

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
pub const REFUSED: &str = "EFI/OTW/REFUSED.TXT";
pub const NOTICE: &str = "EFI/OTW/NOTICE.TXT";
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
    /// Remove `path`; nothing there is fine.
    fn remove(&self, path: &str) -> Result<(), String>;
    fn make_dir(&self, path: &str);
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
        if self.read_file(path).is_err() {
            return Ok(());
        }
        crate::fat32::Fat32FileSystem::remove(self, path).map_err(|e| format!("{path}: {e:?}"))
    }

    fn make_dir(&self, path: &str) {
        let _ = self.create_dir(path);
    }
}

/// `STAGED.TXT`: the kernel waiting in `STAGED.EFI`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker {
    pub version: String,
    pub size: u64,
    pub sha256: [u8; 32],
}

impl Marker {
    pub fn of(version: &str, bytes: &[u8]) -> Self {
        Self { version: version.into(), size: bytes.len() as u64, sha256: sha256::digest(bytes) }
    }

    pub fn text(&self) -> String {
        format!("version={}\nsize={}\nsha256={}\n", self.version, self.size, sha256::hex(&self.sha256))
    }

    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let marker = MarkerRef::parse(bytes)?;
        Version::parse(marker.version)?;
        Some(Self { version: marker.version.into(), size: marker.size, sha256: marker.sha256 })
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
        if version.is_empty() || !super::manifest::safe_name(version) {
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
    files.make_dir(DIR);
    // An earlier staging is void before any of it is replaced.
    files.remove(MARKER)?;
    files.remove(TRIAL)?;
    files.remove(STAGED_NEW)?;
    files.write(STAGED_NEW, kernel)?;
    let marker = Marker::of(version, kernel);
    if !files.read(STAGED_NEW).is_some_and(|written| marker.matches(&written)) {
        let _ = files.remove(STAGED_NEW);
        return Err(String::from("the new kernel did not read back as written"));
    }
    files.remove(STAGED)?;
    files.rename(STAGED_NEW, STAGED)?;
    files.write(MARKER, marker.text().as_bytes())
}

/// Remove the staging (marker first: then nothing is staged).
pub fn clean_up(files: &dyn Files) -> Result<(), String> {
    files.remove(MARKER)?;
    files.remove(TRIAL)?;
    files.remove(STAGED)?;
    files.remove(STAGED_NEW)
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

/// This kernel, version `own`, was started on trial and reached its
/// desktop: make it the one the firmware boots, the old one kept as
/// `PREVIOUS.EFI`.
pub fn install(files: &dyn Files, own: &str) -> Result<(), String> {
    let marker = staged(files).ok_or("nothing is staged")?;
    if marker.version != own {
        return Err(format!("the staged kernel is {}, this is {own}", marker.version));
    }
    let new = files.read(STAGED).filter(|bytes| marker.matches(bytes)).ok_or("the staged kernel is not the one checked")?;
    if let Some(old) = files.read(BOOT_FILE) {
        if !marker.matches(&old) {
            files.write(PREVIOUS, &old)?;
        }
    }
    files.write(BOOT_FILE, &new)?;
    if !files.read(BOOT_FILE).is_some_and(|written| marker.matches(&written)) {
        return Err(String::from("the new kernel did not read back as written"));
    }
    files.write(NOTICE, Notice::Updated(own.into()).text().as_bytes())?;
    clean_up(files)
}

/// What the next desktop says about an update, once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// OTW was updated to this version.
    Updated(String),
    /// This version did not start, and OTW went back.
    RolledBack(String),
}

impl Notice {
    pub fn text(&self) -> String {
        match self {
            Self::Updated(v) => format!("updated={v}\n"),
            Self::RolledBack(v) => format!("rolledback={v}\n"),
        }
    }

    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let text = core::str::from_utf8(bytes).ok()?.trim();
        if let Some(v) = text.strip_prefix("updated=") {
            return Some(Self::Updated(v.trim().into()));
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
pub(crate) mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// Files in memory; `fail_writes_to` makes writes to that path fail.
    #[derive(Default)]
    pub struct Memory {
        pub files: RefCell<HashMap<String, Vec<u8>>>,
        pub fail_writes_to: Option<&'static str>,
    }

    impl Memory {
        pub fn with(files: &[(&str, &[u8])]) -> Self {
            let memory = Self::default();
            for (path, bytes) in files {
                memory.files.borrow_mut().insert(path.to_string(), bytes.to_vec());
            }
            memory
        }

        pub fn has(&self, path: &str) -> bool {
            self.files.borrow().contains_key(path)
        }

        pub fn get(&self, path: &str) -> Option<Vec<u8>> {
            self.files.borrow().get(path).cloned()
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
            self.files.borrow_mut().insert(path.into(), data.to_vec());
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
        fn make_dir(&self, _: &str) {}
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
        esp.files.borrow_mut().insert(STAGED.into(), b"new kernel, version 0.2.1".to_vec());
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

    #[test]
    fn boot_file_matches_target_architecture() {
        assert_eq!(boot_file_for_arch("aarch64"), "EFI/BOOT/BOOTAA64.EFI");
        assert_eq!(boot_file_for_arch("x86_64"), "EFI/BOOT/BOOTX64.EFI");
    }
}
