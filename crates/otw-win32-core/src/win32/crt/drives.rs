//! The drives a program sees: drive C:'s host folder, a test's own drives, the letters, their roots, file systems and space.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

#[cfg(any(test, feature = "testing"))]
thread_local! {
    /// A unit test's own drive C: (this thread only).
    pub static TEST_DRIVE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    /// A unit test's own drives D: to Z: (this thread only): the letter,
    /// its folder, and the host folder it only shows ([`drive_shows`]).
    pub static TEST_DRIVES: std::cell::RefCell<Vec<(u8, PathBuf, Option<PathBuf>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Host directory backing guest drive C:.
pub fn drive_root() -> PathBuf {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        if let Some(root) = TEST_DRIVE.with(|d| d.borrow().clone()) {
            return root;
        }
    }
    if let Some(root) = std::env::var_os("OTW_DRIVE_C") {
        return PathBuf::from(root);
    }
    // A unit test that did not give itself a drive gets the test process's
    // own, not the user's ~/.otw/C, which every test run on the machine and
    // the user's own programs would share (#182).
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return test_process_drive().to_path_buf();
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".otw").join("C")
}

/// A folder of a unit test's own, `$TMPDIR/otw-NAME-PID`, made empty and
/// removed when the guard is dropped: when the test ends, passed or failed
/// (a failing assertion unwinds through it). A run of the unit tests leaves
/// nothing behind (#190).
#[cfg(any(test, feature = "testing"))]
pub struct TestDir {
    path: PathBuf,
    /// It is the test thread's drive C: (`TEST_DRIVE`) until dropped.
    drive: bool,
}

#[cfg(any(test, feature = "testing"))]
impl TestDir {
    /// `$TMPDIR/otw-NAME-PID-N`, empty. N counts the folders the process
    /// made, so two tests that pick the same NAME (two shell tests both
    /// called their fixture "tasks") still get folders of their own: with
    /// one shared folder, the second to start emptied the first's drive C:
    /// under it, and the first's dropping guard removed the second's (#600).
    pub fn new(name: &str) -> Self {
        static MADE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("otw-{name}-{}-{n}", std::process::id()));
        // One left by a killed run of a process with the same id.
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap_or_else(|e| panic!("make {}: {e}", path.display()));
        Self { path, drive: false }
    }

    /// The same, as the test thread's drive C: until dropped.
    pub fn drive(name: &str) -> Self {
        let mut dir = Self::new(name);
        TEST_DRIVE.with(|d| *d.borrow_mut() = Some(dir.path.clone()));
        dir.drive = true;
        dir
    }

    /// Keep it until the test ends, and its path. For helpers that make a
    /// test's folder but return something else: the guard goes to the test's
    /// thread (libtest runs each test on a thread of its own) and is dropped
    /// with it, as the test ends, passed or failed.
    pub fn kept(self) -> PathBuf {
        thread_local! {
            static KEPT: std::cell::RefCell<Vec<TestDir>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        let path = self.path.clone();
        KEPT.with(|kept| kept.borrow_mut().push(self));
        path
    }
}

#[cfg(any(test, feature = "testing"))]
impl ::core::ops::Deref for TestDir {
    type Target = std::path::Path;

    fn deref(&self) -> &std::path::Path {
        &self.path
    }
}

#[cfg(any(test, feature = "testing"))]
impl AsRef<std::path::Path> for TestDir {
    fn as_ref(&self) -> &std::path::Path {
        &self.path
    }
}

#[cfg(any(test, feature = "testing"))]
impl Drop for TestDir {
    fn drop(&mut self) {
        if self.drive {
            // `try_with`: a kept one is dropped as the thread ends, when
            // TEST_DRIVE may be gone already.
            let _ = TEST_DRIVE.try_with(|d| {
                let mut d = d.borrow_mut();
                if d.as_ref() == Some(&self.path) {
                    *d = None;
                }
            });
        }
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// The unit-test process's drive C: `$TMPDIR/otw-lib-tests-PID`, made
/// empty on first use and removed as the process exits.
#[cfg(any(test, feature = "testing"))]
fn test_process_drive() -> &'static std::path::Path {
    static DRIVE: ::std::sync::OnceLock<PathBuf> = ::std::sync::OnceLock::new();
    extern "C" fn remove() {
        if let Some(drive) = DRIVE.get() {
            let _ = ::std::fs::remove_dir_all(drive);
        }
    }
    DRIVE.get_or_init(|| {
        let drive = ::std::env::temp_dir().join(format!("otw-lib-tests-{}", ::std::process::id()));
        let _ = ::std::fs::remove_dir_all(&drive);
        let _ = ::std::fs::create_dir_all(&drive);
        extern "C" {
            fn atexit(callback: extern "C" fn()) -> ::std::os::raw::c_int;
        }
        // SAFETY: the C library's atexit; `remove` does not unwind.
        unsafe { atexit(remove) };
        drive
    })
}

/// The guest path (`C:\\...`) of a host file inside drive C:'s directory.
/// Make sure drive C: has the folders every Windows installation has.
pub fn prepare_drive() {
    let root = drive_root();
    // (With the legacy user's application data folders, which its
    // programs find in APPDATA, LOCALAPPDATA and ProgramData and make
    // their own folders in, as on Windows where they always exist: #653.)
    for folder in [
        "WINDOWS/SYSTEM",
        "WINDOWS/TEMP",
        "WINDOWS/Desktop",
        "WINDOWS/Start Menu/Programs",
        "WINDOWS/Application Data",
        "WINDOWS/Local Settings/Application Data",
        "WINDOWS/All Users/Application Data",
        // The programs' folders, there on every 64-bit Windows. Git for
        // Windows' installer (Inno Setup) tests whether its folder is
        // writable by making it and taking back what it made: with
        // `C:\Program Files` missing that was the folder it made, and
        // RemoveDirectory of it, not empty, failed, so it took the
        // folder for read-only and installed per user (#2212).
        "Program Files",
        "Program Files (x86)",
    ] {
        let _ = std::fs::create_dir_all(super::drive_file(&root, folder));
    }
    // Windows programs that programs run: OTW carries them out itself
    // (see CreateProcess); installers check that the files exist.
    for (file, what) in [
        ("WINDOWS/RUNDLL32.EXE", "rundll32"),
        ("WINDOWS/SYSTEM/CMD.EXE", "the command prompt"),
        ("WINDOWS/SYSTEM/CONHOST.EXE", "the console host"),
        ("WINDOWS/SYSTEM/regsvr32.exe", "regsvr32"),
        // Where Windows NT has it (System32), as Windows 95 in WINDOWS.
        ("WINDOWS/SYSTEM/rundll32.exe", "rundll32"),
        // What AssocQueryString names for a kind nothing opens (#2463).
        ("WINDOWS/SYSTEM/OpenWith.exe", "the Open with picker"),
        ("WINDOWS/SYSTEM/sc.exe", "the service control manager's sc"),
        ("WINDOWS/SYSTEM/netsh.exe", "netsh"),
        ("WINDOWS/SYSTEM/tasklist.exe", "the process list"),
        ("WINDOWS/SYSTEM/taskkill.exe", "taskkill"),
        ("WINDOWS/SYSTEM/reg.exe", "reg"),
        ("WINDOWS/SYSTEM/services.exe", "the service control manager"),
    ] {
        let path = super::drive_file(&root, file);
        if !path.exists() {
            let _ = std::fs::write(path, format!("MZ OTW: {what} runs built in\r\n"));
        }
    }
    let msiexec = super::drive_file(&root, "WINDOWS/SYSTEM/msiexec.exe");
    if !msiexec.exists() {
        let _ = std::fs::write(msiexec, b"MZ OTW: msiexec runs built in\r\n");
    }
    // Their 32-bit kinds, which a 32-bit program under WOW64 starts by
    // their System32 path through its file system redirector, as on
    // 64-bit Windows (#511: `spawn::builtin_program_for`).
    let wow64 = super::drive_file(&root, "WINDOWS/SysWOW64");
    for file in WOW64_BUILTINS {
        let path = super::drive_file(&wow64, file);
        if !path.exists() {
            let _ = std::fs::create_dir_all(&wow64);
            let _ = std::fs::write(path, b"MZ OTW: the 32-bit kind runs built in\r\n");
        }
    }
    // OTW's own programs: Notepad (#2412).
    crate::win32::dlls::registry::install_drives(&root);
    // Those with a version that programs ask about (#2741).
    crate::win32::system_programs::install(&root);
}

/// The built-in programs that have a 32-bit kind in SysWOW64 (#511).
pub const WOW64_BUILTINS: [&str; 8] = ["cmd.exe", "msiexec.exe", "OpenWith.exe", "reg.exe", "regsvr32.exe", "rundll32.exe", "tasklist.exe", "taskkill.exe"];

pub fn guest_path_of(host: &std::path::Path) -> Option<Vec<u8>> {
    let host = host.canonicalize().ok()?;
    // A file of a folder a drive only shows (the program's own, #894) is
    // on that drive: the drive's folder holds links to it.
    let shown = shown_drives().into_iter().find_map(|(letter, _, shown)| {
        let shown = shown.canonicalize().ok()?;
        host.strip_prefix(&shown).ok().map(|r| (letter, r.to_path_buf()))
    });
    let own = (b'C'..=b'Z').map(|letter| (letter, root_of(letter))).find_map(|(letter, root)| {
        let root = root?.canonicalize().ok()?;
        host.strip_prefix(&root).ok().map(|r| (letter, r.to_path_buf()))
    });
    // (The deeper folder: drive C:'s own inside a folder a drive shows is
    // C:'s, #2119.)
    let (letter, relative) = match (shown, own) {
        (Some(shown), Some(own)) => {
            if own.1.components().count() < shown.1.components().count() {
                own
            } else {
                shown
            }
        }
        (shown, own) => shown.or(own)?,
    };
    let mut path = vec![letter, b':'];
    for component in relative.components() {
        path.push(b'\\');
        path.extend_from_slice(component.as_os_str().to_string_lossy().as_bytes());
    }
    if path.len() == 2 {
        path.push(b'\\');
    }
    Some(path)
}

/// Host directory backing drive D:, if any: the folder of a program
/// started from outside drive C: (`OTW_DRIVE_D`), as if from a CD — one
/// the program may write to: what it changes there is the drive's, not
/// the host folder's ([`show_as_drive`]).
pub fn drive_d_root() -> Option<PathBuf> {
    drive_letter_root(b'D')
}

/// The directory behind another drive, D: to Z: (`OTW_DRIVE_<letter>`):
/// a host folder on a host, a disk's volume (NTFS) on bare metal.
pub fn drive_letter_root(letter: u8) -> Option<PathBuf> {
    let letter = letter.to_ascii_uppercase();
    if !(b'D'..=b'Z').contains(&letter) {
        return None;
    }
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        if let Some(root) = TEST_DRIVES.with(|d| d.borrow().iter().find(|(l, ..)| *l == letter).map(|(_, root, _)| root.clone())) {
            return Some(root);
        }
    }
    std::env::var_os(format!("OTW_DRIVE_{}", letter as char)).map(PathBuf::from)
}

/// What a folder's entry is, as a program sees it: the file a link of a
/// drive that shows a host folder leads to, not the link.
pub fn entry_metadata(entry: &std::fs::DirEntry) -> std::io::Result<std::fs::Metadata> {
    #[cfg(all(feature = "std", unix))]
    if entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
        if let Ok(metadata) = ::std::fs::metadata(entry.path()) {
            return Ok(metadata);
        }
    }
    entry.metadata()
}

/// A folder's entries put in the order Windows lists them on NTFS
/// (FindFirstFile, NtQueryDirectoryFile and all on them), whatever order
/// the host or the volume gave: by the names' upcased UTF-16 units
/// (`otw_fs::filesystem::name_order`), as measured on Windows (#1587,
/// lbdir1566.c rounds 1 and 5). Every OTW drive lists so, the FAT32 ones
/// too (Windows lists a FAT volume in its directory's own order, which a
/// host folder does not have; the programs were tried on NTFS).
pub fn in_listing_order(entries: &mut [(Vec<u8>, std::fs::Metadata)]) {
    entries.sort_by(|a, b| otw_fs::filesystem::name_order(&String::from_utf8_lossy(&a.0), &String::from_utf8_lossy(&b.0)));
}

/// The drives there are, as GetLogicalDrives says: bit 0 for A:, 2 for C:.
pub fn drive_letters() -> u32 {
    // (And the letters mapped to shares, #479, or that a program defined,
    // #2260.)
    own_drive_letters() | crate::win32::netfs::mapped_letters() | dos_defined::defined_letters()
}

/// The drives that are OTW's own: no share's, none a program defined.
pub fn own_drive_letters() -> u32 {
    (b'D'..=b'Z').filter(|&l| drive_letter_root(l).is_some()).fold(1 << 2, |mask, l| mask | 1 << (l - b'A'))
}

/// The drives' roots as GetLogicalDriveStrings gives them ("C:\", ...).
pub fn drive_strings() -> Vec<u8> {
    let mask = drive_letters();
    let mut list = Vec::new();
    for letter in b'A'..=b'Z' {
        if mask & 1 << (letter - b'A') != 0 {
            list.extend_from_slice(&[letter, b':', b'\\', 0]);
        }
    }
    list.push(0);
    list
}

/// What a drive's file system is called and its label (FAT32 for C:), the
/// one a program gave it (#2694) before its volume's own.
pub fn drive_file_system(letter: u8) -> (String, String) {
    let letter = dos_defined::drive_behind(letter).to_ascii_uppercase() as char;
    let kind = std::env::var(format!("OTW_DRIVE_{letter}_FS")).unwrap_or_else(|_| "FAT32".into());
    let label = labels::label_set(letter as u8).unwrap_or_else(|| std::env::var(format!("OTW_DRIVE_{letter}_LABEL")).unwrap_or_else(|_| "OTW".into()));
    (kind, label)
}

/// A drive's free and total bytes and its cluster size, as the volume
/// behind it says (#482: the 8 GB free OTW reported for a drive C: of
/// 2 GB let LibreOffice's installer start an install that could not
/// fit). None when unknown.
pub fn drive_space(letter: u8) -> Option<(u64, u64, u32)> {
    let root = root_of(dos_defined::drive_behind(letter))?;
    crate::platform::load::disk_space(&root.to_string_lossy())
}

/// The NT device a drive letter's volume is (`\Device\HarddiskVolume1`
/// for C:, 2 for D:, ...): what an NT path starts with
/// (`procs::api::device_path`) and QueryDosDevice names (#1410).
pub fn volume_device(letter: u8) -> String {
    format!("\\Device\\HarddiskVolume{}", u32::from(letter.to_ascii_uppercase().saturating_sub(b'C')) + 1)
}

/// The drive letter a root path names (`C:\`, `d:`), its first byte (a
/// unit, wide); C: for none or a path without one. `va` whole: a 64-bit
/// program's may be above 4 GiB with a low half of 0, no NULL (#2028).
pub fn root_letter(memory: &mut dyn crate::win32::GuestMemory, va: u64, wide: bool) -> u8 {
    if va == 0 {
        return b'C';
    }
    let bytes = memory.read_bytes_at(va, if wide { 4 } else { 2 }).unwrap_or_default();
    let (first, second) = if wide { (bytes.first().copied(), bytes.get(2).copied()) } else { (bytes.first().copied(), bytes.get(1).copied()) };
    match (first, second) {
        (Some(letter), Some(b':')) if letter.is_ascii_alphabetic() => letter.to_ascii_uppercase(),
        _ => b'C',
    }
}

/// The host directory behind a drive letter.
pub(super) fn root_of(drive: u8) -> Option<PathBuf> {
    match drive.to_ascii_uppercase() {
        b'C' => Some(drive_root()),
        letter => drive_letter_root(letter),
    }
}
