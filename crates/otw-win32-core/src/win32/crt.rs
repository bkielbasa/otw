//! MSVCRT20 runtime pieces backed by the guest heap and host files, plus the
//! host file layer shared with KERNEL32's file APIs.
//!
//! Guest paths on drive C: map to a host directory (`OTW_DRIVE_C`, default
//! `~/.otw/C`). Components are matched case-insensitively, like FAT.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    io::{Read, Seek, SeekFrom, Write},
    path::PathBuf,
};

use crate::win32::security::{access, Decision, FileOp, Token};
use crate::win32::{read_cstr, write_cstr, ApiContext, ApiOutcome, GuestMemory};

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
    ] {
        let _ = std::fs::create_dir_all(root.join(folder));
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
        ("WINDOWS/SYSTEM/sc.exe", "the service control manager's sc"),
        ("WINDOWS/SYSTEM/netsh.exe", "netsh"),
        ("WINDOWS/SYSTEM/services.exe", "the service control manager"),
    ] {
        let path = root.join(file);
        if !path.exists() {
            let _ = std::fs::write(path, format!("MZ OTW: {what} runs built in\r\n"));
        }
    }
    let msiexec = root.join("WINDOWS/SYSTEM/msiexec.exe");
    if !msiexec.exists() {
        let _ = std::fs::write(msiexec, b"MZ OTW: msiexec runs built in\r\n");
    }
    // Their 32-bit kinds, which a 32-bit program under WOW64 starts by
    // their System32 path through its file system redirector, as on
    // 64-bit Windows (#511: `spawn::builtin_program_for`).
    let wow64 = root.join("WINDOWS/SysWOW64");
    for file in WOW64_BUILTINS {
        let path = wow64.join(file);
        if !path.exists() {
            let _ = std::fs::create_dir_all(&wow64);
            let _ = std::fs::write(path, b"MZ OTW: the 32-bit kind runs built in\r\n");
        }
    }
}

/// The built-in programs that have a 32-bit kind in SysWOW64 (#511).
pub const WOW64_BUILTINS: [&str; 4] = ["cmd.exe", "msiexec.exe", "regsvr32.exe", "rundll32.exe"];

pub fn guest_path_of(host: &std::path::Path) -> Option<Vec<u8>> {
    let host = host.canonicalize().ok()?;
    // A file of a folder a drive only shows (the program's own, #894) is
    // on that drive: the drive's folder holds links to it.
    let shown = shown_drives().into_iter().find_map(|(letter, _, shown)| {
        let shown = shown.canonicalize().ok()?;
        host.strip_prefix(&shown).ok().map(|r| (letter, r.to_path_buf()))
    });
    let (letter, relative) = shown.or_else(|| {
        (b'C'..=b'Z').map(|letter| (letter, root_of(letter))).find_map(|(letter, root)| {
            let root = root?.canonicalize().ok()?;
            host.strip_prefix(&root).ok().map(|r| (letter, r.to_path_buf()))
        })
    })?;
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

// ── A host folder shown as a drive ───────────────────────────────────────
//
// The hosted runner shows the folder of a program started from outside
// drive C: as drive D:. That folder is the user's: the checkout's
// `binaries/guests`, a folder of installers, a download folder. With the
// folder itself as the drive (before #894), a program that wrote, renamed
// or deleted `D:\...` changed the user's files.
//
// The drive is a folder of its own instead (`OTW_DRIVE_<letter>`), which
// holds a symbolic link to each entry of the folder it shows
// (`OTW_DRIVE_<letter>_SHOWS`). Reading and listing go through the links,
// so nothing is copied to start a program. What a program changes becomes
// the drive's own first ([`own_on_shown_drive`]): a folder on the way to
// what it changes becomes a real folder of links to the shown folder's
// entries, a file it opens to write becomes a copy. Deleting or renaming
// takes or moves a link. The program sees a drive it can write to, as it
// did; the host folder keeps every byte, name and time.
//
// A drive the user names (`OTW_DRIVE_D=<folder>`) is that folder itself,
// read and written: that is how to ask for the old behaviour. Bare metal
// has no host folders.

/// The host folder a drive only shows (`OTW_DRIVE_<letter>_SHOWS`): the
/// drive's own folder holds links to its entries. None for a drive that
/// is its folder (C:, one the user named), and on bare metal.
pub fn drive_shows(letter: u8) -> Option<PathBuf> {
    let letter = letter.to_ascii_uppercase();
    if !(b'D'..=b'Z').contains(&letter) {
        return None;
    }
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        if let Some(shown) = TEST_DRIVES.with(|d| d.borrow().iter().find(|(l, ..)| *l == letter).map(|(.., shown)| shown.clone())) {
            return shown;
        }
    }
    shown_folders().into_iter().find(|(l, _)| *l == letter).map(|(_, shown)| shown)
}

/// The folders the process's drives show, by letter, as the environment
/// says (`OTW_DRIVE_<letter>_SHOWS`). Asked on every file call: read
/// once, and again when [`show_as_drive`] makes one.
#[cfg(all(feature = "std", unix))]
fn shown_folders() -> Vec<(u8, PathBuf)> {
    if let Some(list) = SHOWN.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return list.clone();
    }
    let list: Vec<(u8, PathBuf)> =
        (b'D'..=b'Z').filter_map(|letter| Some((letter, PathBuf::from(::std::env::var_os(format!("OTW_DRIVE_{}_SHOWS", letter as char))?)))).collect();
    *SHOWN.write().unwrap_or_else(|e| e.into_inner()) = Some(list.clone());
    list
}

/// (No host folders to show: bare metal, a host without links.)
#[cfg(not(all(feature = "std", unix)))]
fn shown_folders() -> Vec<(u8, PathBuf)> {
    Vec::new()
}

#[cfg(all(feature = "std", unix))]
static SHOWN: ::std::sync::RwLock<Option<Vec<(u8, PathBuf)>>> = ::std::sync::RwLock::new(None);

/// Whether any drive shows a host folder (asked on every file call).
fn any_shown_drive() -> bool {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() && TEST_DRIVES.with(|d| d.borrow().iter().any(|(.., shown)| shown.is_some())) {
        return true;
    }
    !shown_folders().is_empty()
}

/// The drives that only show a host folder: letter, the drive's own
/// folder, the folder shown.
fn shown_drives() -> Vec<(u8, PathBuf, PathBuf)> {
    if !any_shown_drive() {
        return Vec::new();
    }
    (b'D'..=b'Z').filter_map(|letter| drive_shows(letter).and_then(|shown| Some((letter, drive_letter_root(letter)?, shown)))).collect()
}

/// Make `view` a folder that shows `folder`: a link to each of its
/// entries (none to `view` itself, should it be in there).
#[cfg(all(feature = "std", unix))]
pub fn show_folder(view: &std::path::Path, folder: &std::path::Path) -> ::std::io::Result<()> {
    ::std::fs::create_dir_all(view)?;
    for entry in ::std::fs::read_dir(folder)? {
        let entry = entry?;
        if entry.path() != view {
            ::std::os::unix::fs::symlink(entry.path(), view.join(entry.file_name()))?;
        }
    }
    Ok(())
}

/// A drive that shows a host folder, for as long as this is kept: its
/// own folder is removed with it.
#[cfg(all(feature = "std", unix))]
pub struct ShownDrive {
    view: PathBuf,
    letter: char,
    folder: PathBuf,
}

#[cfg(all(feature = "std", unix))]
impl ShownDrive {
    /// How many files of its own the drive holds: those the program made
    /// there or changed (the copies), in the drive's own folders. The
    /// links to what the host folder holds are not counted, nor followed.
    pub fn own_files(&self) -> usize {
        fn count(folder: &std::path::Path) -> usize {
            let Ok(entries) = ::std::fs::read_dir(folder) else { return 0 };
            entries
                .flatten()
                .map(|entry| match entry.file_type() {
                    Ok(kind) if kind.is_dir() => count(&entry.path()),
                    Ok(kind) if kind.is_file() => 1,
                    _ => 0,
                })
                .sum()
        }
        count(&self.view)
    }

    /// What to tell the user when the run ends and the drive goes: that
    /// what the program wrote on it goes with it, and how to keep such
    /// files (#933). None when the drive holds nothing of its own.
    pub fn parting_words(&self) -> Option<String> {
        let (count, letter) = (self.own_files(), self.letter);
        (count != 0).then(|| {
            format!(
                "drive {letter}: showed {folder} and held {count} file{s} the program wrote or changed there; {they} dropped with the run and the folder is as it was. \
                 To let a program write to the folder itself, run it with OTW_DRIVE_{letter}={folder}",
                folder = self.folder.display(),
                s = if count == 1 { "" } else { "s" },
                they = if count == 1 { "it is" } else { "they are" },
            )
        })
    }
}

#[cfg(all(feature = "std", unix))]
impl Drop for ShownDrive {
    fn drop(&mut self) {
        if let Some(words) = self.parting_words() {
            eprintln!("{words}");
        }
        // (Links are removed, never followed.)
        let _ = ::std::fs::remove_dir_all(&self.view);
    }
}

/// Show the host folder `folder` as drive `letter` of this process and
/// the programs it starts (`OTW_DRIVE_<letter>`, `_SHOWS`): the drive's
/// own folder is `$TMPDIR/otw-drive-<letter>-<pid>`, gone when what comes
/// back is dropped, and with it what the program wrote there. One left
/// by a process that was killed is removed first.
#[cfg(all(feature = "std", unix))]
pub fn show_as_drive(letter: u8, folder: &std::path::Path) -> ::std::io::Result<ShownDrive> {
    let letter = letter.to_ascii_uppercase() as char;
    let drive = make_shown_drive(&::std::env::temp_dir(), letter, folder)?;
    ::std::env::set_var(format!("OTW_DRIVE_{letter}"), &drive.view);
    ::std::env::set_var(format!("OTW_DRIVE_{letter}_SHOWS"), folder);
    *SHOWN.write().unwrap_or_else(|e| e.into_inner()) = None;
    Ok(drive)
}

/// [`show_as_drive`]'s folder for the drive, made in `temp`.
#[cfg(all(feature = "std", unix))]
fn make_shown_drive(temp: &std::path::Path, letter: char, folder: &std::path::Path) -> ::std::io::Result<ShownDrive> {
    let prefix = format!("otw-drive-{letter}-");
    for entry in ::std::fs::read_dir(temp).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(pid) = name.strip_prefix(&prefix).and_then(|pid| pid.parse::<i32>().ok()) else { continue };
        // SAFETY: signal 0 only asks whether the process exists.
        let gone = unsafe { libc::kill(pid, 0) } != 0 && ::std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        if gone || pid as u32 == ::std::process::id() {
            let _ = ::std::fs::remove_dir_all(entry.path());
        }
    }
    let view = temp.join(format!("{prefix}{}", ::std::process::id()));
    show_folder(&view, folder)?;
    Ok(ShownDrive { view, letter, folder: folder.to_path_buf() })
}

/// A unit test's drive `letter` (this thread's): the folder `view`,
/// showing the host folder `folder` as [`show_as_drive`] makes one.
#[cfg(all(any(test, feature = "testing"), feature = "std", unix))]
pub fn test_show_as_drive(letter: u8, view: &std::path::Path, folder: &std::path::Path) {
    show_folder(view, folder).unwrap();
    TEST_DRIVES.with(|d| d.borrow_mut().push((letter.to_ascii_uppercase(), view.to_path_buf(), Some(folder.to_path_buf()))));
}

/// Whether `host` is in a folder a drive only shows and not the drive's
/// own: reached through a link of the drive. No guest call may change
/// such a file ([`shown_only`]).
fn in_shown_folder(host: &std::path::Path) -> bool {
    let drives = shown_drives();
    if drives.is_empty() {
        return false;
    }
    // (One that is not there yet is where its folder is.)
    let real = host.canonicalize().ok().or_else(|| Some(host.parent()?.canonicalize().ok()?.join(host.file_name()?)));
    let Some(real) = real else { return false };
    drives.iter().any(|(_, view, shown)| {
        let inside = |folder: &PathBuf| folder.canonicalize().is_ok_and(|folder| real.starts_with(folder));
        inside(shown) && !inside(view)
    })
}

/// The host path of an open file, as the host says (not the path it was
/// opened by): what the handle is on, whatever its name shows now.
#[cfg(all(feature = "std", unix))]
fn opened_path(file: &::std::fs::File) -> Option<PathBuf> {
    use ::std::os::unix::io::AsRawFd;
    #[cfg(target_os = "linux")]
    {
        ::std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).ok()
    }
    #[cfg(target_os = "macos")]
    {
        use ::std::os::unix::ffi::OsStringExt;
        let mut buffer = vec![0u8; libc::PATH_MAX as usize];
        // SAFETY: F_GETPATH writes at most PATH_MAX bytes, NUL included.
        if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, buffer.as_mut_ptr()) } != 0 {
            return None;
        }
        buffer.truncate(buffer.iter().position(|&b| b == 0)?);
        Some(PathBuf::from(::std::ffi::OsString::from_vec(buffer)))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = file.as_raw_fd();
        None
    }
}

/// Whether the open file `file` is a file of the host folder a drive
/// only shows: a handle opened (to read) while its path still showed the
/// host's file. Asked of the handle, not of the path it was opened by:
/// the path may be the drive's own copy by now (another handle opened it
/// to write) or lead elsewhere (the link was renamed), and a copy of the
/// handle (DuplicateHandle, one a child inherited or another process was
/// passed) is on the same file (#933). Such a handle never changes the
/// file: its times are not set through it.
pub fn open_on_shown(file: &std::fs::File) -> bool {
    #[cfg(all(feature = "std", unix))]
    if any_shown_drive() {
        return opened_path(file).is_some_and(|path| in_shown_folder(&path));
    }
    let _ = file;
    false
}

#[cfg(all(feature = "std", unix))]
thread_local! {
    /// In [`replacing_whole`].
    static REPLACING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `resolving`, which resolves ([`resolve`], `Paths::resolve`) the
/// path of a file its caller then replaces whole (CopyFile's target, a
/// file opened with CREATE_ALWAYS or TRUNCATE_EXISTING, a move's target):
/// on a drive that only shows a host folder the file does not become a
/// copy of the host's first, which would be thrown away (#933). The
/// folders on the way become the drive's own as ever, and the file stays
/// a link: the caller puts the new file in its place ([`replace_shown`]
/// before it writes there; a rename takes the link's place by itself).
pub fn replacing_whole<R>(resolving: impl FnOnce() -> R) -> R {
    #[cfg(all(feature = "std", unix))]
    {
        let before = REPLACING.with(|r| r.replace(true));
        let result = resolving();
        REPLACING.with(|r| r.set(before));
        result
    }
    #[cfg(not(all(feature = "std", unix)))]
    resolving()
}

/// `host`, resolved in [`replacing_whole`], is replaced whole now: where
/// it is still a link of a drive that only shows a host folder, an empty
/// file of the drive's own takes the link's place (made beside it and
/// moved over it), for the caller to write. A read-only file is left: it
/// is not replaced, and what opens the file refuses ([`open_host_with`]).
/// False: `host` still shows the host's file and must not be written.
pub fn replace_shown(host: &std::path::Path) -> bool {
    #[cfg(all(feature = "std", unix))]
    if any_shown_drive() && shown_drives().iter().any(|(_, view, _)| host.starts_with(view)) {
        let link = ::std::fs::symlink_metadata(host).is_ok_and(|m| m.file_type().is_symlink());
        if link && host.is_file() && !crate::win32::fileattr::read_only(host) {
            let beside = host.with_file_name(format!(".otw-own-{}", host.file_name().unwrap_or_default().to_string_lossy()));
            let made = ::std::fs::File::create(&beside).and_then(|_| ::std::fs::rename(&beside, host));
            if made.is_err() {
                let _ = ::std::fs::remove_file(&beside);
            }
        }
    }
    !shown_only(host)
}

/// Before a call changes `host`, a path on a drive that only shows a
/// host folder: what it changes becomes the drive's own. Each folder on
/// the way that is still a link becomes a real folder holding links to
/// the shown folder's entries; the file itself, when it is a link and
/// `write` (opened to write, its attributes set, a copy's or a move's
/// target), becomes a copy of the file shown, with its time. A link that
/// is deleted or renamed is left: the link goes, the file shown stays.
#[cfg(all(feature = "std", unix))]
fn own_on_shown_drive(host: &std::path::Path, write: bool) {
    // (Two threads of a program may come for the same folder: file calls
    // do their disk work without the process's lock.)
    static MAKING: ::std::sync::Mutex<()> = ::std::sync::Mutex::new(());
    if !any_shown_drive() {
        return;
    }
    let Some((_, view, _)) = shown_drives().into_iter().find(|(_, view, _)| host.starts_with(view)) else { return };
    let Ok(rest) = host.strip_prefix(&view) else { return };
    let _making = MAKING.lock().unwrap_or_else(|e| e.into_inner());
    let parts: Vec<_> = rest.components().collect();
    let mut at = view.clone();
    for (index, part) in parts.iter().enumerate() {
        at.push(part);
        let Ok(metadata) = ::std::fs::symlink_metadata(&at) else { return };
        if !metadata.file_type().is_symlink() {
            continue;
        }
        let Ok(shown) = ::std::fs::read_link(&at) else { return };
        // (Beside it first, then in its place: nothing sees it half made.)
        let beside = at.with_file_name(format!(".otw-own-{}", at.file_name().unwrap_or_default().to_string_lossy()));
        let made = if shown.is_dir() {
            let _ = ::std::fs::remove_dir_all(&beside);
            show_folder(&beside, &shown).and_then(|()| ::std::fs::remove_file(&at)).and_then(|()| ::std::fs::rename(&beside, &at))
        } else if index + 1 == parts.len() && write {
            copy_with_time(&shown, &beside).and_then(|()| ::std::fs::rename(&beside, &at))
        } else {
            return;
        };
        if made.is_err() {
            let _ = ::std::fs::remove_dir_all(&beside).or_else(|_| ::std::fs::remove_file(&beside));
            return;
        }
    }
}

/// Before code that changes host paths itself (not a guest's file call:
/// the desktop shell's copy, move, delete and unzip, #952) changes
/// `host`: on a drive that only shows a host folder, the folders on the
/// way become the drive's own, and the file too when it is a link and
/// `write` (as [`own_on_shown_drive`]). Nothing elsewhere.
pub fn own_before_change(host: &std::path::Path, write: bool) {
    #[cfg(all(feature = "std", unix))]
    own_on_shown_drive(host, write);
    #[cfg(not(all(feature = "std", unix)))]
    let _ = (host, write);
}

/// Before such code writes `host` whole (creates it, or replaces what is
/// there): [`own_before_change`] for the folders on the way, and a file
/// that is still a link to the host's becomes an empty file of the
/// drive's own ([`replace_shown`]). False: it must not be written (a
/// read-only file the drive only shows).
pub fn own_to_replace(host: &std::path::Path) -> bool {
    own_before_change(host, false);
    replace_shown(host)
}

/// Copy a file with its time of last change.
#[cfg(all(feature = "std", unix))]
fn copy_with_time(from: &std::path::Path, to: &std::path::Path) -> ::std::io::Result<()> {
    ::std::fs::copy(from, to)?;
    if let Ok(modified) = ::std::fs::metadata(from).and_then(|m| m.modified()) {
        // (A read-only file's copy is read-only: set through the path.)
        let _ = ::std::fs::File::open(to).and_then(|file| file.set_modified(modified));
    }
    Ok(())
}

/// Move `from` to `to` (host files), as `std::fs::rename` does. What
/// leaves a drive that only shows a host folder is copied out whole and
/// then removed from the drive: a link moved to another drive would
/// stay a link there, and a later write through it would change the
/// file shown (#894).
pub fn move_host(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    #[cfg(all(feature = "std", unix))]
    own_on_shown_drive(to, false);
    #[cfg(all(feature = "std", unix))]
    if shown_drives().iter().any(|(_, view, _)| from.starts_with(view) && !to.starts_with(view)) {
        fn copy_out(from: &std::path::Path, to: &std::path::Path) -> ::std::io::Result<()> {
            if from.is_dir() {
                ::std::fs::create_dir(to)?;
                for entry in ::std::fs::read_dir(from)? {
                    let entry = entry?;
                    copy_out(&entry.path(), &to.join(entry.file_name()))?;
                }
                Ok(())
            } else {
                copy_with_time(from, to)
            }
        }
        copy_out(from, to)?;
        // (The links and the drive's own files: no link is followed.)
        return if ::std::fs::symlink_metadata(from)?.is_dir() { ::std::fs::remove_dir_all(from) } else { ::std::fs::remove_file(from) };
    }
    std::fs::rename(from, to)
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

/// The drives there are, as GetLogicalDrives says: bit 0 for A:, 2 for C:.
pub fn drive_letters() -> u32 {
    // (And the letters mapped to shares, #479.)
    (b'D'..=b'Z').filter(|&l| drive_letter_root(l).is_some()).fold(1 << 2, |mask, l| mask | 1 << (l - b'A')) | crate::win32::netfs::mapped_letters()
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

/// What a drive's file system is called and its label (FAT32 for C:).
pub fn drive_file_system(letter: u8) -> (String, String) {
    let letter = letter.to_ascii_uppercase() as char;
    let kind = std::env::var(format!("OTW_DRIVE_{letter}_FS")).unwrap_or_else(|_| "FAT32".into());
    let label = std::env::var(format!("OTW_DRIVE_{letter}_LABEL")).unwrap_or_else(|_| "OTW".into());
    (kind, label)
}

/// A drive's free and total bytes and its cluster size, as the volume
/// behind it says (#482: the 8 GB free OTW reported for a drive C: of
/// 2 GB let LibreOffice's installer start an install that could not
/// fit). None when unknown.
pub fn drive_space(letter: u8) -> Option<(u64, u64, u32)> {
    let root = root_of(letter)?;
    crate::platform::load::disk_space(&root.to_string_lossy())
}

/// The drive letter a root path names (`C:\`, `d:`), its first byte (a
/// unit, wide); C: for none or a path without one.
pub fn root_letter(memory: &mut dyn crate::win32::GuestMemory, va: u32, wide: bool) -> u8 {
    if va == 0 {
        return b'C';
    }
    let bytes = memory.read_bytes(va, if wide { 4 } else { 2 }).unwrap_or_default();
    let (first, second) = if wide { (bytes.first().copied(), bytes.get(2).copied()) } else { (bytes.first().copied(), bytes.get(1).copied()) };
    match (first, second) {
        (Some(letter), Some(b':')) if letter.is_ascii_alphabetic() => letter.to_ascii_uppercase(),
        _ => b'C',
    }
}

/// The host directory behind a drive letter.
fn root_of(drive: u8) -> Option<PathBuf> {
    match drive.to_ascii_uppercase() {
        b'C' => Some(drive_root()),
        letter => drive_letter_root(letter),
    }
}

// ── A path's text ────────────────────────────────────────────────────────
//
// Inside OTW a guest path is UTF-8 (`translate` reads it so). A program's
// A function takes and gives its paths in the ANSI code page, as on
// Windows: "café" is 0x63 0x61 0x66 0xE9, and a name with a character the
// code page lacks reaches it with '?' there. Its W function takes and
// gives any Unicode name, and reaches the A function's code (OTW's W
// functions call their A ones) with the path in UTF-8. Which form an A
// function has is the call's: the program's own call (`SystemCalls::call`)
// is in the code page, a call of OTW's own code (`dispatch_with_memory`:
// a W function's, the shell's) in UTF-8 (#706).

/// Which form the paths of a thread's current call are in, while it lasts
/// (the form before it comes back when it is dropped).
pub struct PathText<'a> {
    ctx: &'a ApiContext,
    thread: u32,
    was_utf8: bool,
    utf8: bool,
}

impl<'a> PathText<'a> {
    /// OTW's own call: paths in UTF-8.
    pub fn utf8(ctx: &'a ApiContext, thread: u32) -> Self {
        Self::set(ctx, thread, true)
    }

    /// The program's call: paths in the code page.
    pub fn code_page(ctx: &'a ApiContext, thread: u32) -> Self {
        Self::set(ctx, thread, false)
    }

    fn set(ctx: &'a ApiContext, thread: u32, utf8: bool) -> Self {
        let was_utf8 = mark_utf8(ctx, thread, utf8);
        Self { ctx, thread, was_utf8, utf8 }
    }
}

impl Drop for PathText<'_> {
    fn drop(&mut self) {
        if self.was_utf8 != self.utf8 {
            mark_utf8(self.ctx, self.thread, self.was_utf8);
        }
    }
}

/// Mark `thread`'s paths UTF-8 or not; whether they were.
fn mark_utf8(ctx: &ApiContext, thread: u32, utf8: bool) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let list = &mut shared.utf8_paths;
    let at = list.iter().position(|&t| t == thread);
    match (at, utf8) {
        (Some(_), true) | (None, false) => {}
        (None, true) => list.push(thread),
        (Some(at), false) => {
            list.swap_remove(at);
        }
    }
    at.is_some()
}

/// Whether the current call of the thread `memory` runs takes its paths
/// in UTF-8 (OTW's own call) rather than in the code page.
pub fn paths_utf8(ctx: &ApiContext, memory: &dyn GuestMemory) -> bool {
    let thread = memory.current_thread();
    ctx.shared.borrow().utf8_paths.contains(&thread)
}

/// A path an A function was given, as OTW's paths are (UTF-8): from the
/// code page for the program's call.
pub fn path_in(ctx: &ApiContext, memory: &dyn GuestMemory, bytes: Vec<u8>) -> Vec<u8> {
    if bytes.is_ascii() || paths_utf8(ctx, memory) {
        bytes
    } else {
        ansi_path(&bytes)
    }
}

/// Code-page bytes as a UTF-8 path.
pub fn ansi_path(bytes: &[u8]) -> Vec<u8> {
    crate::win32::unicode::ansi_to_string(bytes).into_bytes()
}

/// The NUL-terminated path an A function was given at `va` ([`path_in`]).
pub fn read_path(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u32) -> Vec<u8> {
    let bytes = read_cstr(memory, va);
    path_in(ctx, memory, bytes)
}

/// A path (UTF-8) as an A function gives it: in the code page for the
/// program's call, a best fit or '?' for what it lacks, as Windows gives
/// it (#707).
pub fn path_out(ctx: &ApiContext, memory: &dyn GuestMemory, path: &[u8]) -> Vec<u8> {
    if path.is_ascii() || paths_utf8(ctx, memory) {
        path.to_vec()
    } else {
        crate::win32::unicode::string_to_cp(&String::from_utf8_lossy(path))
    }
}

/// Text an A function was given (an environment variable's name or
/// value, #783) as a string: from the code page for the program's call
/// (0xE9 is é in Windows-1252), UTF-8 for OTW's own ([`path_in`]'s rule).
pub fn text_in(ctx: &ApiContext, memory: &dyn GuestMemory, bytes: &[u8]) -> String {
    if paths_utf8(ctx, memory) {
        String::from_utf8_lossy(bytes).into_owned()
    } else {
        String::from_utf16_lossy(&crate::win32::unicode::cp_to_wide(crate::win32::unicode::ACP, bytes))
    }
}

/// A path a W function was given (UTF-16) as OTW's paths are (UTF-8).
pub fn wide_path(units: &[u16]) -> Vec<u8> {
    String::from_utf16_lossy(units).into_bytes()
}

/// A path (UTF-8) as a W function gives it.
pub fn path_wide(path: &[u8]) -> Vec<u16> {
    String::from_utf8_lossy(path).encode_utf16().collect()
}

/// Translate a guest path to a host path. Existing components are matched
/// case-insensitively; missing ones are kept as given.
///
/// Always the drive's own file, never one OTW only shows there (a font
/// of OTW's set in the fonts folder: [`shown_path`]): what comes back
/// may be written, renamed or deleted, and callers do (a move put off
/// until restart, a sandbox's broker deleting for its child, attributes
/// set through a handle: #892).
pub fn host_path(guest: &[u8]) -> Option<PathBuf> {
    translate_for(guest, true).map(|(host, _)| host)
}

/// [`host_path`] for a caller that writes the file itself (`std::fs::write`
/// and the like) and not through an open ([`open_host_with`], which
/// refuses a file a drive only shows): on a drive that shows a host
/// folder, a file that is still a link to the host's becomes the drive's
/// own copy first, as [`resolve`] makes it for a write (#933).
/// `a_host_path_is_written_only_by_the_writers_listed` holds who writes
/// what [`host_path`] gave.
pub fn host_path_to_write(guest: &[u8]) -> Option<PathBuf> {
    let host = host_path(guest)?;
    #[cfg(all(feature = "std", unix))]
    if any_shown_drive() {
        own_on_shown_drive(&host, true);
    }
    Some(host)
}

/// The host file a guest path shows, to read and never to change: the
/// drive's own file, or where it has none a file OTW shows in its place
/// (a font of OTW's set in C:\WINDOWS\Fonts, on a host a file of
/// `fonts/` beside the sources).
pub fn shown_path(guest: &[u8]) -> Option<PathBuf> {
    translate(guest).map(|(host, _)| host)
}

/// Whether `host` is a file OTW shows on the drive without the drive
/// holding it: one in a folder OTW's fonts are read from that is not on
/// a drive. No guest call may change such a file (on a host it is the
/// checkout's `fonts/`, or the host's own fonts with OTW_FONT_DIRS).
/// Never on bare metal, where OTW's fonts are drive C:'s own files.
pub fn shown_only(host: &std::path::Path) -> bool {
    (crate::win32::fonts::is_in_font_dirs(host) && !(b'C'..=b'Z').filter_map(root_of).any(|root| host.starts_with(root))) || in_shown_folder(host)
}

/// Whether the guest path `guest` (absolute) shows such a file
/// ([`shown_only`]): a font of OTW's set the drive has no file of its
/// own for.
pub fn shows_only(guest: &[u8]) -> bool {
    // (Asked on every open: nothing is looked up for a path elsewhere.)
    if in_fonts_folder(guest) {
        return translate(guest).is_some_and(|(host, _)| shown_only(&host));
    }
    // A file of the host folder a drive shows, until the drive has its
    // own copy (#894).
    let guest = guest.strip_prefix(b"\\\\?\\").unwrap_or(guest);
    guest.len() >= 2 && guest[1] == b':' && drive_shows(guest[0]).is_some() && translate(guest).is_some_and(|(host, _)| host.exists() && in_shown_folder(&host))
}

/// Whether a guest path is a file's in C:\WINDOWS\Fonts.
fn in_fonts_folder(guest: &[u8]) -> bool {
    const FOLDER: &[u8] = b"C:\\WINDOWS\\FONTS\\";
    let guest = guest.strip_prefix(b"\\\\?\\").unwrap_or(guest);
    guest.len() > FOLDER.len() && guest[..FOLDER.len()].iter().zip(FOLDER).all(|(&a, &b)| a.to_ascii_uppercase() == b || (a == b'/' && b == b'\\'))
}

/// The rights of a file handle that change the file beside its data
/// (which `kernel32::file_access` reads): FILE_WRITE_EA,
/// FILE_WRITE_ATTRIBUTES (SetFileTime, SetFileInformationByHandle),
/// DELETE, WRITE_DAC, WRITE_OWNER.
pub const CHANGING_RIGHTS: u32 = 0x10 | 0x100 | 0x1_0000 | 0x4_0000 | 0x8_0000;

/// The name in a folder of `names` whose 8.3 name is `alias`
/// (`otw_fs::filesystem::short_names`: what the file dialogs give an
/// old-style program for a name with a space, #748).
pub fn short_alias_of(names: &[String], alias: &str) -> Option<String> {
    if !alias.contains('~') {
        return None;
    }
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let short = otw_fs::filesystem::short_names(&refs);
    short.iter().position(|s| s.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(alias))).map(|i| names[i].clone())
}

/// `components` below `root`, each spelled as its directory stores it
/// when it is there (any case names an entry, and its 8.3 name), else as
/// given.
#[cfg(feature = "std")]
fn stored_names(root: &std::path::Path, components: &[&str]) -> Vec<String> {
    let mut path = root.to_path_buf();
    let mut names = Vec::new();
    for component in components {
        let listed = || std::fs::read_dir(&path).ok().into_iter().flatten().filter_map(Result::ok).map(|entry| entry.file_name().to_string_lossy().into_owned());
        let matched = listed().find(|name| otw_fs::filesystem::same_name(name, component)).or_else(|| {
            // (Listed again only for a name that may be an 8.3 one.)
            component.contains('~').then(|| short_alias_of(&listed().collect::<Vec<_>>(), component)).flatten()
        });
        let name = matched.unwrap_or_else(|| component.to_string());
        path.push(&name);
        names.push(name);
    }
    names
}

/// `components` below `root`, each spelled as its directory stores it
/// when it is there, else as given. The drive matches names in any case
/// and by 8.3 alias in one walk down the path: translating a path listed
/// every folder on it, a component at a time (each a walk from the root),
/// on every file call, and one of the folders was IndexedDB's, with a file
/// per record (Firefox's first run, #93).
#[cfg(not(feature = "std"))]
fn stored_names(root: &std::path::Path, components: &[&str]) -> Vec<String> {
    std::fs::spelled(root, components)
}

/// A guest path's host file and the path spelled as the drive stores it
/// (`C:\Program Files\x` for `c:\progra~1\X`): what access is decided on.
fn translate(guest: &[u8]) -> Option<(PathBuf, String)> {
    translate_for(guest, false)
}

/// [`translate`]; `changing`: for a call that writes the file or deletes
/// it, which is the drive's own file, never one of OTW's set of fonts.
/// On a host that set is `fonts/` beside the sources, shown in the fonts
/// folder: an installer that put its own Carlito-Regular.ttf in
/// C:\WINDOWS\Fonts (LibreOffice's, an older one whose full name is
/// "Carlito", not "Carlito Regular") wrote over the committed file, and
/// whatever read the set afterwards got the installer's fonts (#891).
/// A file the program put there is the one it reads back.
fn translate_for(guest: &[u8], changing: bool) -> Option<(PathBuf, String)> {
    let text = String::from_utf8_lossy(guest).replace('/', "\\");
    // Win32 file namespace paths (\\?\C:\...) are the plain paths.
    let text = text.strip_prefix("\\\\?\\").map(str::to_string).unwrap_or(text);
    // The fonts folder shows the host's fonts (see `win32::fonts`).
    let upper = text.to_ascii_uppercase();
    if let Some(name) = upper.strip_prefix("C:\\WINDOWS\\FONTS\\") {
        if !changing && !name.contains('\\') && std::env::var_os("OTW_NO_HOST_FONTS").is_none() {
            if let Some(path) = crate::win32::fonts::db().host_path(name) {
                let own = on_drive(&text).is_some_and(|(own, _)| own != path && own.exists());
                if !own {
                    return Some((path, format!("C:\\WINDOWS\\FONTS\\{name}")));
                }
            }
        }
    }
    let found = on_drive(&text);
    // On a drive that only shows a host folder, what a caller may change
    // is in folders of the drive's own (#894): never a file reached
    // through a link to one of the host's folders, which deleting or
    // making a file would change.
    #[cfg(all(feature = "std", unix))]
    if changing && any_shown_drive() {
        if let Some((host, _)) = &found {
            own_on_shown_drive(host, false);
        }
    }
    found
}

/// The host file of a path on one of the drives, and the path as the
/// drive spells it.
fn on_drive(text: &str) -> Option<(PathBuf, String)> {
    let mut rest = text;
    let mut drive = b'C';
    if rest.len() >= 2 && rest.as_bytes()[1] == b':' {
        drive = rest.as_bytes()[0];
        rest = &rest[2..];
    }
    let root = root_of(drive)?;
    let _ = std::fs::create_dir_all(&root);
    // `..` goes up (not above the drive's root), then the names are
    // looked up as the drive spells them.
    let mut parts: Vec<&str> = Vec::new();
    for component in rest.split('\\').filter(|c| !c.is_empty() && *c != ".") {
        if component == ".." {
            parts.pop();
        } else {
            parts.push(component);
        }
    }
    let stored = stored_names(&root, &parts);
    let mut path = root.clone();
    for name in &stored {
        path.push(name);
    }
    let guest = format!("{}:\\{}", drive.to_ascii_uppercase() as char, stored.join("\\"));
    Some((path, guest))
}

/// The host file behind a guest path for `op`, as the process's token
/// allows (`security::access`): `Err(5)` (ERROR_ACCESS_DENIED) when it may
/// not, `Err(3)` off the drives. Every file API comes through here (or
/// [`host_path_in`] for reading), so a program cannot get around it.
/// Redirected to the user's virtual store (an old program writing to
/// `C:\WINDOWS`), the store's file comes back, its folder made — and for
/// a write to a file only the original has, a copy of the original first,
/// so the program changes its own copy of what was there.
pub fn resolve(ctx: &ApiContext, guest: &[u8], op: FileOp) -> Result<PathBuf, u32> {
    let paths = Paths::of(ctx);
    // (Matching each component lists its folder: disk work.)
    crate::win32::slow::io(ctx, || paths.resolve(guest, op))
}

/// [`resolve`] past the file system redirector: the path as it is, for a
/// 32-bit process too (Windows Installer, a 64-bit service on Windows;
/// the loader's search by name, which takes only DLLs of the process's
/// kind wherever it finds them).
pub fn resolve_unredirected(ctx: &ApiContext, guest: &[u8], op: FileOp) -> Result<PathBuf, u32> {
    let paths = Paths::of(ctx).unredirected();
    crate::win32::slow::io(ctx, || paths.resolve(guest, op))
}

/// What turning a process's guest paths into host files needs from the
/// process — who it acts as and its current directory — taken out of it,
/// so that the disk work can be done without the process's lock (`slow`).
#[derive(Clone, Debug)]
pub struct Paths {
    token: Token,
    current_dir: Vec<u8>,
    /// A 32-bit process: it reads a system file from the other of its
    /// system folders when its own lacks it ([`other_system_folder`]).
    x86: bool,
    /// A thread of a 32-bit process under WOW64 (one told it runs on
    /// 64-bit Windows) with the file system redirector on
    /// ([`wow64_path`]). A Windows 95 program has none: it is told its
    /// system folder is `SYSTEM`, and knows nothing of `System32`.
    redirect: bool,
}

impl Paths {
    pub fn of(ctx: &ApiContext) -> Self {
        let token = crate::win32::security::handles::effective(ctx);
        let shared = ctx.shared.borrow();
        let x86 = !shared.x64;
        let redirect = x86 && shared.needs_nt && !shared.fs_redirection_off.contains(&shared.current_thread);
        Self { token, current_dir: shared.current_dir.clone(), x86, redirect }
    }

    /// The token the paths are checked for.
    pub fn token(&self) -> &Token {
        &self.token
    }

    /// The paths as they are, with no file system redirector (Windows
    /// Installer's, which is a 64-bit service on Windows).
    pub fn unredirected(mut self) -> Self {
        self.x86 = false;
        self.redirect = false;
        self
    }

    /// [`absolute`] against the process's current directory, as the
    /// process's file system redirector shows it ([`wow64_path`]).
    pub fn absolute(&self, guest: &[u8]) -> Vec<u8> {
        let path = absolute_in(&self.current_dir, guest);
        if self.redirect { wow64_path(&path).unwrap_or(path) } else { path }
    }

    /// [`resolve`].
    pub fn resolve(&self, guest: &[u8], op: FileOp) -> Result<PathBuf, u32> {
        let path = self.absolute(guest);
        let host = resolve_as(&self.token, &path, op);
        self.or_other_system_folder(&path, op, host, |path| resolve_as(&self.token, path, op))
    }

    /// [`resolve_existing`].
    pub fn resolve_existing(&self, guest: &[u8], op: FileOp) -> Result<PathBuf, u32> {
        let path = self.absolute(guest);
        let host = resolve_checked(&self.token, &path, op, true);
        self.or_other_system_folder(&path, op, host, |path| resolve_checked(&self.token, path, op, true))
    }

    /// A 32-bit process reading a file in one of its system folders that
    /// is only in the other: a drive's 32-bit system files from before
    /// SysWOW64 are in `SYSTEM` ([`other_system_folder`]).
    fn or_other_system_folder(
        &self,
        path: &[u8],
        op: FileOp,
        host: Result<PathBuf, u32>,
        again: impl FnOnce(&[u8]) -> Result<PathBuf, u32>,
    ) -> Result<PathBuf, u32> {
        if !self.x86 || op != FileOp::Read {
            return host;
        }
        let Some(other) = other_system_folder(path) else {
            return host;
        };
        let missing = match &host {
            Ok(found) => !found.exists(),
            Err(code) => *code == 2 || *code == 3,
        };
        if !missing {
            return host;
        }
        match again(&other) {
            Ok(other) if other.is_file() && !is_64_bit_image(&other) => Ok(other),
            _ => host,
        }
    }
}

/// 64-bit Windows' system folder for 32-bit programs.
pub const SYSWOW64: &str = "C:\\WINDOWS\\SysWOW64";

/// The folders under `System32` that 64-bit Windows does not redirect for
/// 32-bit programs.
const NOT_REDIRECTED: [&str; 5] = ["catroot", "catroot2", "drivers\\etc", "logfiles", "spool"];

/// What a 32-bit program's path names under 64-bit Windows' file system
/// redirector, when it is not the path itself: `C:\WINDOWS\System32\...`
/// is `C:\WINDOWS\SysWOW64\...` (but for a few folders, [`NOT_REDIRECTED`]),
/// and `C:\WINDOWS\Sysnative\...` the 64-bit system folder, OTW's
/// `C:\WINDOWS\SYSTEM`. `path` is absolute.
pub fn wow64_path(path: &[u8]) -> Option<Vec<u8>> {
    let under = |folder: &[u8]| -> Option<&[u8]> {
        let head = path.get(..folder.len())?;
        if !head.eq_ignore_ascii_case(folder) {
            return None;
        }
        let rest = &path[folder.len()..];
        (rest.is_empty() || rest[0] == b'\\' || rest[0] == b'/').then_some(rest)
    };
    if let Some(rest) = under(b"C:\\WINDOWS\\System32") {
        let inner = String::from_utf8_lossy(rest).replace('/', "\\");
        let inner = inner.trim_start_matches('\\');
        let exempt = NOT_REDIRECTED.iter().any(|folder| {
            inner.len() >= folder.len()
                && inner[..folder.len()].eq_ignore_ascii_case(folder)
                && inner[folder.len()..].chars().next().is_none_or(|c| c == '\\')
        });
        return (!exempt).then(|| [SYSWOW64.as_bytes(), rest].concat());
    }
    under(b"C:\\WINDOWS\\Sysnative").map(|rest| [b"C:\\WINDOWS\\SYSTEM".as_slice(), rest].concat())
}

/// The same file in the other of a 32-bit program's system folders:
/// `SysWOW64`'s in `SYSTEM` and the other way round. A drive's 32-bit
/// system files from before OTW had SysWOW64 are in `SYSTEM`, which a
/// Windows 95 program still has as its system folder.
pub fn other_system_folder(path: &[u8]) -> Option<Vec<u8>> {
    const SYSTEM: &[u8] = b"C:\\WINDOWS\\SYSTEM\\";
    const WOW64: &[u8] = b"C:\\WINDOWS\\SysWOW64\\";
    for (from, to) in [(WOW64, SYSTEM), (SYSTEM, WOW64)] {
        if !path.get(..from.len()).is_some_and(|head| head.eq_ignore_ascii_case(from)) {
            continue;
        }
        // A file in the folder itself, not further down.
        let name = &path[from.len()..];
        if name.is_empty() || name.iter().any(|&b| b == b'\\' || b == b'/') {
            return None;
        }
        return Some([to, name].concat());
    }
    None
}

/// A file in the 64-bit `System32` as it may be in `SYSTEM`, OTW's
/// 64-bit system folder, where its built-in programs' files are.
pub fn system32_in_system(path: &[u8]) -> Option<Vec<u8>> {
    const SYSTEM32: &[u8] = b"C:\\WINDOWS\\SYSTEM32\\";
    if !path.get(..SYSTEM32.len()).is_some_and(|head| head.eq_ignore_ascii_case(SYSTEM32)) {
        return None;
    }
    let name = &path[SYSTEM32.len()..];
    if name.is_empty() || name.iter().any(|&b| b == b'\\' || b == b'/') {
        return None;
    }
    Some([b"C:\\WINDOWS\\SYSTEM\\".as_slice(), name].concat())
}

/// Whether a file is a 64-bit (PE32+) image: not one a 32-bit program
/// finds in place of its own.
fn is_64_bit_image(host: &std::path::Path) -> bool {
    let Ok(bytes) = std::fs::read(host) else { return false };
    let Some(pe) = bytes.get(0x3C..0x40).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize) else { return false };
    bytes.get(pe..pe + 4) == Some(b"PE\0\0".as_slice()) && bytes.get(pe + 24..pe + 26) == Some([0x0B, 0x02].as_slice())
}

/// [`resolve`] for a call that only works on a file that is there (open
/// an existing file for writing, change its attributes): a file that is
/// not there is `ERROR_FILE_NOT_FOUND` even where the process could not
/// write (#162).
pub fn resolve_existing(ctx: &ApiContext, guest: &[u8], op: FileOp) -> Result<PathBuf, u32> {
    let paths = Paths::of(ctx);
    crate::win32::slow::io(ctx, || paths.resolve_existing(guest, op))
}

/// [`resolve`] for a full guest path, as `token` (the shell acting for
/// its user, a program being loaded).
pub fn resolve_as(token: &Token, guest: &[u8], op: FileOp) -> Result<PathBuf, u32> {
    resolve_checked(token, guest, op, false)
}

/// What Windows answers for a denied `op` on `host` before it checks the
/// caller's rights (#162): it looks the name up first. A folder on the way
/// that is not there is `ERROR_PATH_NOT_FOUND`; a file that is not there
/// is `ERROR_FILE_NOT_FOUND` for what needs the file (reading, listing,
/// deleting, being renamed, or `existing`: opening it for writing); a
/// folder that is there is `ERROR_ALREADY_EXISTS` for making it. `None`:
/// the denial stands (making a new file, writing one that is there).
pub fn lookup_error(host: &std::path::Path, op: FileOp, existing: bool) -> Option<u32> {
    let there = host.exists();
    if !there && !host.parent().is_some_and(|parent| parent.is_dir()) {
        return Some(3); // ERROR_PATH_NOT_FOUND
    }
    match op {
        FileOp::Read | FileOp::List | FileOp::Delete if !there => Some(2), // ERROR_FILE_NOT_FOUND
        FileOp::Write if existing && !there => Some(2),
        FileOp::CreateFolder if there => Some(183), // ERROR_ALREADY_EXISTS
        _ => None,
    }
}

fn resolve_checked(token: &Token, guest: &[u8], op: FileOp, existing: bool) -> Result<PathBuf, u32> {
    use crate::win32::security::object_acl;
    // (Anything but reading and listing: making a folder too.)
    let (host, stored) = translate_for(guest, !matches!(op, FileOp::Read | FileOp::List)).ok_or(3u32)?;
    // A font of OTW's set the program opens to write: its own copy on
    // the drive (#891).
    let font = if op == FileOp::Write && !host.exists() { translate(guest).map(|(font, _)| font).filter(|font| *font != host && font.is_file()) } else { None };
    let making = matches!(op, FileOp::Write | FileOp::CreateFolder) && !existing && !host.exists();
    // Making one that is not there: what was kept for an old one of that
    // name (a DACL, a label, an owner) is gone with it (#530).
    if matches!(op, FileOp::Write | FileOp::CreateFolder) && object_acl::any_file_security() && !host.exists() {
        if let Some(object) = object_acl::file(&stored) {
            object_acl::forget_tree(&object);
        }
    }
    let exists = |path: &str| host_path(path.as_bytes()).is_some_and(|p| p.exists());
    match access::file(token, op, &stored, &exists) {
        Decision::Allow => {
            // Made in C:\ProgramData: its creator's to change (#537).
            if making && access::records_creator(&stored) {
                if let Some(object) = object_acl::file(&stored) {
                    object_acl::set_owner(object, object_acl::default_owner(token));
                }
            }
            if let Some(font) = font {
                if let Some(parent) = host.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::copy(font, &host);
            }
            // On a drive that only shows a host folder: what the call
            // changes is the drive's own first (#894).
            #[cfg(all(feature = "std", unix))]
            if op == FileOp::Write && any_shown_drive() {
                // (Not a copy of a file the caller replaces whole, #933.)
                own_on_shown_drive(&host, !REPLACING.with(std::cell::Cell::get));
            }
            Ok(host)
        }
        Decision::Deny => {
            if let Some(code) = lookup_error(&host, op, existing) {
                return Err(code);
            }
            if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
                eprintln!("[access] {} denied {op:?} {stored}", token.user.name);
            }
            Err(access::ACCESS_DENIED)
        }
        Decision::Redirect(store) => {
            let target = host_path(store.as_bytes()).ok_or(3u32)?;
            if matches!(op, FileOp::Write | FileOp::CreateFolder) {
                if let Some(parent) = target.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let original = font.as_ref().unwrap_or(&host);
                if !target.exists() && original.is_file() {
                    let _ = std::fs::copy(original, &target);
                }
            }
            Ok(target)
        }
    }
}

/// A guest path made absolute against the process's current directory
/// (`C:\` unless SetCurrentDirectory changed it).
pub fn absolute(ctx: &ApiContext, guest: &[u8]) -> Vec<u8> {
    let current = ctx.shared.borrow().current_dir.clone();
    absolute_in(&current, guest)
}

/// Whether a path is a UNC path (`\\server\...`, `//server/...`), not a
/// device's (`\\.\`, `\\?\`).
pub fn is_unc(path: &[u8]) -> bool {
    let slash = |b: u8| b == b'\\' || b == b'/';
    path.len() > 2 && slash(path[0]) && slash(path[1]) && !(matches!(path[2], b'.' | b'?') && path.get(3).is_none_or(|&b| slash(b)))
}

/// A UNC path's `\\server\share`.
fn unc_root(path: &[u8]) -> Vec<u8> {
    let parts: Vec<&[u8]> = path[2..].split(|&b| b == b'\\' || b == b'/').take(2).collect();
    [b"\\\\".as_slice(), &parts.join(&b'\\')].concat()
}

/// [`absolute`] against `current` (a current directory).
pub fn absolute_in(current: &[u8], guest: &[u8]) -> Vec<u8> {
    // A network path (#479): `\\?\UNC\server\share` is `\\server\share`.
    if let Some(rest) = guest.strip_prefix(b"\\\\?\\UNC\\") {
        return [b"\\\\".as_slice(), rest].concat();
    }
    let guest = guest.strip_prefix(b"\\\\?\\").unwrap_or(guest);
    let has_drive = guest.len() >= 2 && guest[1] == b':';
    if has_drive || is_unc(guest) {
        return guest.to_vec();
    }
    if guest.first().is_some_and(|b| *b == b'\\' || *b == b'/') {
        // The root of the current drive (of the current share, #479).
        if is_unc(current) {
            return [unc_root(current).as_slice(), guest].concat();
        }
        let drive = if current.len() >= 2 && current[1] == b':' { current[..2].to_vec() } else { b"C:".to_vec() };
        return [drive.as_slice(), guest].concat();
    }
    let mut path = current.to_vec();
    if !path.ends_with(b"\\") {
        path.push(b'\\');
    }
    path.extend_from_slice(guest);
    path
}

/// GetFullPathName: `path` made absolute against `current_dir` with `.`
/// and `..` resolved, as Windows does it. Device and file namespace paths
/// (`\\?\C:\...`, `\\.\PIPE\...`) come back as they are: SQLite opens
/// Firefox's `\\?\` paths through GetFullPathNameW, and `C:` put before
/// one named a file that is not there.
pub fn full_path_name(current_dir: &[u8], path: &[u8]) -> Vec<u8> {
    if path.starts_with(b"\\\\?\\") || path.starts_with(b"\\\\.\\") {
        return path.to_vec();
    }
    // Relative to a current directory on a share (#479).
    let has_drive = path.len() >= 2 && path[1] == b':';
    if is_unc(current_dir) && !is_unc(path) && !has_drive {
        return full_path_name(b"C:\\", &absolute_in(current_dir, path));
    }
    let path: Vec<u8> = path.iter().map(|&b| if b == b'/' { b'\\' } else { b }).collect();
    let drive = if current_dir.len() >= 2 && current_dir[1] == b':' { current_dir[..2].to_vec() } else { b"C:".to_vec() };
    // The root that `..` may not climb above, and the rest of the path.
    let (root, rest): (Vec<u8>, Vec<u8>) = if path.starts_with(b"\\\\") {
        // \\server\share is the root of a UNC path.
        let parts: Vec<&[u8]> = path[2..].splitn(3, |&b| b == b'\\').collect();
        let share = parts.iter().take(2).copied().collect::<Vec<_>>().join(&b'\\');
        ([b"\\\\".as_slice(), &share].concat(), parts.get(2).map(|r| r.to_vec()).unwrap_or_default())
    } else if path.len() >= 2 && path[1] == b':' {
        let tail = &path[2..];
        let tail = if tail.first() == Some(&b'\\') {
            tail.to_vec()
        } else if current_dir.len() >= 2 && current_dir[..2].eq_ignore_ascii_case(&path[..2]) {
            // C:name is relative to the current directory of that drive.
            [&current_dir[2..], b"\\".as_slice(), tail].concat()
        } else {
            [b"\\".as_slice(), tail].concat()
        };
        (path[..2].to_vec(), tail)
    } else if path.first() == Some(&b'\\') {
        (drive, path.clone())
    } else {
        let dir = if current_dir.len() >= 2 && current_dir[1] == b':' { &current_dir[2..] } else { b"\\".as_slice() };
        (drive, [dir, b"\\".as_slice(), &path].concat())
    };
    let mut parts: Vec<&[u8]> = Vec::new();
    for part in rest.split(|&b| b == b'\\') {
        match part {
            b"" | b"." => {}
            b".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    let mut full = root;
    for part in &parts {
        full.push(b'\\');
        full.extend_from_slice(part);
    }
    // A path that names a folder keeps its closing backslash (and a
    // drive's root is `C:\`).
    if (parts.is_empty() || path.ends_with(b"\\")) && !full.ends_with(b"\\") {
        full.push(b'\\');
    }
    full
}

/// A virtualized process's virtual-store copy of a folder, when it has
/// one: its contents show as part of the folder (FindFirstFile).
pub fn virtual_dir(ctx: &ApiContext, guest: &[u8]) -> Option<PathBuf> {
    let (_, stored) = translate(&absolute(ctx, guest))?;
    let token = ctx.shared.borrow().token.clone();
    let store = access::virtual_store_path(&token, &stored)?;
    host_path(store.as_bytes()).filter(|p| p.is_dir())
}

/// The host file behind a guest path, to read or ask about (relative
/// paths resolved against the current directory): [`resolve`] for
/// [`FileOp::Read`], `None` when the process may not.
pub fn host_path_in(ctx: &ApiContext, guest: &[u8]) -> Option<PathBuf> {
    match resolve(ctx, guest, FileOp::Read) {
        Ok(path) => Some(path),
        Err(code) => {
            ctx.shared.borrow_mut().last_error = code;
            None
        }
    }
}

/// Why moving `from` to `to` failed, as Windows says it: no such file
/// (2), no such folder to move it to (3), or access denied (5).
pub fn move_error(from: &std::path::Path, to: &std::path::Path) -> u32 {
    if !from.exists() {
        2
    } else if to.parent().is_some_and(|p| !p.is_dir()) {
        3
    } else {
        5
    }
}

/// What a host file or folder on one of the drives is to what OTW keeps
/// for files (`object_acl`): its guest path's object. None off the drives.
pub fn object_of_host(host: &std::path::Path) -> Option<crate::win32::security::object_acl::Object> {
    let (letter, rest) = (b'C'..=b'Z').find_map(|letter| {
        let root = root_of(letter)?;
        host.strip_prefix(&root).ok().map(|rest| (letter, rest.to_path_buf()))
    })?;
    let mut path = format!("{}:", letter as char);
    for component in rest.components() {
        path.push('\\');
        path.push_str(&component.as_os_str().to_string_lossy());
    }
    crate::win32::security::object_acl::file(&path)
}

/// A file or folder was moved or renamed from `from` to `to` (host
/// files, `to` there now): what is kept for it goes with it (#536).
/// Every move a program asks for comes here when it is done: MoveFile,
/// MoveFileEx (and NtSetInformationFile's rename through it),
/// SHFileOperation, the CRT's rename, the moves pending until a restart.
pub fn note_moved(from: &std::path::Path, to: &std::path::Path) {
    use crate::win32::security::object_acl;
    if !object_acl::any_file_security() {
        return;
    }
    if let (Some(from), Some(target)) = (object_of_host(from), object_of_host(to)) {
        object_acl::moved(&from, &target, to.is_dir());
    }
}

/// A file or folder (and what was in it) was deleted: what is kept for it
/// is forgotten (#536).
pub fn note_deleted(host: &std::path::Path) {
    use crate::win32::security::object_acl;
    if !object_acl::any_file_security() {
        return;
    }
    if let Some(object) = object_of_host(host) {
        object_acl::forget_tree(&object);
    }
}

/// A file or folder `token`'s process made at `host` without a descriptor
/// of its own (a copy): it inherits what its folder hands down, and is
/// its creator's where that matters (`object_acl::created`).
pub fn note_made(token: &Token, host: &std::path::Path) {
    use crate::win32::security::object_acl;
    if !object_acl::any_file_security() {
        return;
    }
    if let Some(object) = object_of_host(host) {
        object_acl::created(object, object_acl::default_owner(token));
    }
}

/// What `file_paths` holds for a handle to the NUL device.
const NUL_DEVICE: &[u8] = b"\\\\.\\NUL";

/// Whether a path names the NUL device: `NUL` in any folder (Windows
/// keeps the device names everywhere), `NUL.txt`, `\\.\NUL`.
pub fn is_null_device(path: &[u8]) -> bool {
    let path = path.strip_suffix(b":").unwrap_or(path);
    let name = path.rsplit(|&b| b == b'\\' || b == b'/' || b == b':').next().unwrap_or(path);
    let stem = name.split(|&b| b == b'.').next().unwrap_or(name);
    let stem = stem.strip_suffix(b" ").unwrap_or(stem);
    stem.eq_ignore_ascii_case(b"nul")
}

pub fn is_null_handle(ctx: &ApiContext, handle: u32) -> bool {
    let shared = ctx.shared.borrow();
    !shared.files.contains_key(&handle) && shared.file_paths.get(&handle).is_some_and(|path| path == NUL_DEVICE)
}

/// Open a host file and register it under a new guest handle. `NUL` is
/// the device that reads as empty and takes any writes.
pub fn open_file(
    ctx: &ApiContext,
    path: &[u8],
    read: bool,
    write: bool,
    create: bool,
    truncate: bool,
    must_not_exist: bool,
) -> Result<u32, u32> {
    open_file_with(ctx, path, read, write, create, truncate, must_not_exist, false)
}

/// `open_file`, for a handle that appends if `append`: every write at the
/// end of the file, wherever its position is (FILE_APPEND_DATA without
/// FILE_WRITE_DATA, the C library's `_O_APPEND`, #580).
#[allow(clippy::too_many_arguments)]
pub fn open_file_with(
    ctx: &ApiContext,
    path: &[u8],
    read: bool,
    write: bool,
    create: bool,
    truncate: bool,
    must_not_exist: bool,
    append: bool,
) -> Result<u32, u32> {
    if is_null_device(path) {
        return Ok(register_null_device(ctx));
    }
    let op = if write || create || truncate { FileOp::Write } else { FileOp::Read };
    let paths = Paths::of(ctx);
    // The file is read (whole, on the bare-metal kernel) without the
    // process's lock; the handle is made with it.
    let file = crate::win32::slow::io(ctx, || {
        // Opening one that is there: not there is "not found" first (#162).
        let resolve = || if create { paths.resolve(path, op) } else { paths.resolve_existing(path, op) };
        // (Emptied as it is opened: no copy of what a drive shows, #933.)
        let host = if truncate { replacing_whole(resolve)? } else { resolve()? };
        if truncate && !(must_not_exist && host.exists()) {
            replace_shown(&host);
        }
        open_host_with(&host, read, write, create, truncate, must_not_exist, append)
    })?;
    Ok(register_file(ctx, file))
}

/// Open a host file (no process state: what `open_file` does without the
/// process's lock).
pub fn open_host(
    host: &std::path::Path,
    read: bool,
    write: bool,
    create: bool,
    truncate: bool,
    must_not_exist: bool,
) -> Result<std::fs::File, u32> {
    open_host_with(host, read, write, create, truncate, must_not_exist, false)
}

/// `open_host`, appending if `append` (see `open_file_with`): the host's
/// own append mode (O_APPEND), which every copy of the handle
/// (`try_clone`, DuplicateHandle) shares, and which no seek changes.
pub fn open_host_with(
    host: &std::path::Path,
    read: bool,
    write: bool,
    create: bool,
    truncate: bool,
    must_not_exist: bool,
    append: bool,
) -> Result<std::fs::File, u32> {
    if must_not_exist && host.exists() {
        return Err(80); // ERROR_FILE_EXISTS
    }
    // A file OTW only shows on the drive (a font of its own set) is never
    // opened to write, whatever path led here (#892): `resolve` gives a
    // write the drive's own copy.
    if (write || create || truncate || append) && shown_only(host) {
        return Err(5); // ERROR_ACCESS_DENIED
    }
    // A read-only file is not written (#773): not on a host that would
    // let OTW (as root, or a drive without permissions), not on FAT.
    if (write || truncate || append) && crate::win32::fileattr::read_only(host) {
        return Err(5); // ERROR_ACCESS_DENIED
    }
    // A folder opened for writing (CreateFile with
    // FILE_FLAG_BACKUP_SEMANTICS and GENERIC_WRITE, to set its times or
    // attributes) is opened for reading on the host, which opens no
    // directory to write: a handle to it writes no data anyway.
    let folder = !must_not_exist && host.is_dir();
    let write = write && !folder;
    let append = append && write;
    let host_error = |error: std::io::Error| -> u32 {
        match error.kind() {
            std::io::ErrorKind::NotFound => 2,
            std::io::ErrorKind::PermissionDenied => 5,
            _ => 31,
        }
    };
    // Appending and truncating at once is refused by the host's
    // OpenOptions, and a handle that only appends cannot set the file's
    // length on a Windows host (SetEndOfFile needs FILE_WRITE_DATA): the
    // file is emptied through a handle of its own first.
    if append && truncate {
        std::fs::OpenOptions::new().write(true).create(create).truncate(true).open(host).map_err(host_error)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options
        .read(read || !write)
        .write(write)
        .append(append)
        .create(create && write)
        .truncate(truncate && write && !append);
    // A folder (CreateFile with FILE_FLAG_BACKUP_SEMANTICS, NtOpenFile
    // with FILE_DIRECTORY_FILE: what FindFirstFile's NtOpenFile through a
    // sandbox's broker opens, #398): a Windows host opens a directory only
    // with FILE_FLAG_BACKUP_SEMANTICS, and is "access denied" without it.
    #[cfg(all(feature = "std", windows))]
    if host.is_dir() {
        use ::std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0200_0000);
    }
    options.open(host).map_err(host_error)
}

/// A new guest handle for an open file.
pub fn register_file(ctx: &ApiContext, file: std::fs::File) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let handle = shared.alloc_handle() | 0x0070_0000;
    shared.files.insert(handle, file);
    handle
}

/// A new guest handle for the NUL device.
pub fn register_null_device(ctx: &ApiContext) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let handle = shared.alloc_handle() | 0x0070_0000;
    shared.file_paths.insert(handle, NUL_DEVICE.to_vec());
    handle
}

/// Let go of a file a handle had: what its handles changed is written
/// back (the whole file, on the bare-metal kernel) without the process's
/// lock, once the handle is out of the process's tables.
pub fn drop_file(ctx: &ApiContext, file: std::fs::File) {
    crate::win32::slow::io(ctx, move || drop(file));
}

pub fn read_file(ctx: &ApiContext, handle: u32, length: usize) -> Option<Vec<u8>> {
    if is_null_handle(ctx, handle) {
        return Some(Vec::new());
    }
    if !ctx.shared.borrow().files.contains_key(&handle) {
        // A pipe (a standard handle its parent gave it): what there is,
        // nothing at its end.
        if let Some(read) = crate::win32::ipc::pipe_read(ctx, handle, length.min(u32::MAX as usize) as u32) {
            return Some(read.unwrap_or_default());
        }
        crate::win32::ipc::adopt_files(ctx, &[handle as u64]);
    }
    let mut shared = ctx.shared.borrow_mut();
    let file = shared.files.get_mut(&handle)?;
    // No more than the file has left: a program reading a small file with
    // a big buffer does not have that much memory cleared for nothing.
    let left = match (file.stream_position(), file.metadata()) {
        (Ok(at), Ok(metadata)) if metadata.is_file() => metadata.len().saturating_sub(at) as usize,
        _ => length,
    };
    let mut buffer = vec![0u8; length.min(left).min(64 << 20)];
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(_) => return None,
        }
    }
    buffer.truncate(filled);
    Some(buffer)
}

pub fn write_file(ctx: &ApiContext, handle: u32, bytes: &[u8]) -> Option<usize> {
    if is_null_handle(ctx, handle) {
        return Some(bytes.len());
    }
    if !ctx.shared.borrow().files.contains_key(&handle) {
        // A pipe (a standard handle its parent gave it).
        if let Some(written) = crate::win32::ipc::pipe_write(ctx, handle, bytes) {
            return written.ok();
        }
        crate::win32::ipc::adopt_files(ctx, &[handle as u64]);
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        let file = shared.files.get_mut(&handle)?;
        file.write_all(bytes).ok()?;
    }
    // (A handle given a time of -1 keeps it, #752.)
    crate::win32::kernel32::after_handle_write(ctx, handle);
    Some(bytes.len())
}

pub fn seek_file(ctx: &ApiContext, handle: u32, offset: i64, whence: u32) -> Option<u64> {
    if is_null_handle(ctx, handle) {
        return Some(0);
    }
    let mut shared = ctx.shared.borrow_mut();
    let file = shared.files.get_mut(&handle)?;
    let from = match whence {
        // Before the start: refused (ERROR_NEGATIVE_SEEK, see
        // SetFilePointer).
        0 if offset < 0 => return None,
        0 => SeekFrom::Start(offset as u64),
        1 => SeekFrom::Current(offset),
        _ => SeekFrom::End(offset),
    };
    file.seek(from).ok()
}

pub fn file_size(ctx: &ApiContext, handle: u32) -> Option<u64> {
    if is_null_handle(ctx, handle) {
        return Some(0);
    }
    let shared = ctx.shared.borrow();
    shared.files.get(&handle)?.metadata().ok().map(|m| m.len())
}

pub fn close_file(ctx: &ApiContext, handle: u32) -> bool {
    if is_null_handle(ctx, handle) {
        return ctx.shared.borrow_mut().file_paths.remove(&handle).is_some();
    }
    let file = ctx.shared.borrow_mut().files.remove(&handle);
    match file {
        Some(file) => {
            crate::win32::kernel32::release_kept_times(ctx, handle, &file);
            drop_file(ctx, file);
            // A file on a share: what the handle wrote goes back (#479).
            crate::win32::netfs::close(ctx, handle);
            true
        }
        None => false,
    }
}

// ── C runtime ────────────────────────────────────────────────────────────

/// Guest addresses of CRT data tables, created on first use.
#[derive(Clone, Copy, Debug, Default)]
pub struct CrtTables {
    pub pctype: u32,
    pub pctype_slot: u32,
    pub mbctype: u32,
    pub mb_cur_max: u32,
    pub tm: u32,
    pub strtok: u32,
}

fn tables(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> CrtTables {
    let existing = ctx.shared.borrow().crt_tables;
    if existing.pctype != 0 {
        return existing;
    }
    let shared = ctx.shared.borrow_mut();
    let base = shared.heap.alloc(0x800).unwrap_or(0);
    drop(shared);
    let t = CrtTables {
        pctype: base + 2, // index -1 is valid (EOF)
        pctype_slot: base + 0x400,
        mbctype: base + 0x410,
        mb_cur_max: base + 0x520,
        tm: base + 0x530,
        strtok: base + 0x560,
    };
    let mut table = vec![0u8; 2 + 512];
    for c in 0..256usize {
        let b = c as u8;
        let mut flags: u16 = 0;
        if b.is_ascii_uppercase() {
            flags |= 0x1 | 0x100;
        }
        if b.is_ascii_lowercase() {
            flags |= 0x2 | 0x100;
        }
        if b.is_ascii_digit() {
            flags |= 0x4;
        }
        if matches!(b, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r') {
            flags |= 0x8;
        }
        if b.is_ascii_punctuation() {
            flags |= 0x10;
        }
        if b < 0x20 || b == 0x7F {
            flags |= 0x20;
        }
        if b == b' ' {
            flags |= 0x40;
        }
        if b.is_ascii_hexdigit() {
            flags |= 0x80;
        }
        table[2 + c * 2..4 + c * 2].copy_from_slice(&flags.to_le_bytes());
    }
    let _ = memory.write_bytes(base, &table);
    let _ = memory.write_u32(t.pctype_slot, t.pctype);
    let _ = memory.write_bytes(t.mbctype, &[0u8; 260]);
    let _ = memory.write_u32(t.mb_cur_max, 1);
    ctx.shared.borrow_mut().crt_tables = t;
    t
}

fn ctype_flags(c: u32) -> u32 {
    let b = (c & 0xFF) as u8;
    let mut flags = 0;
    if b.is_ascii_uppercase() {
        flags |= 0x1;
    }
    if b.is_ascii_lowercase() {
        flags |= 0x2;
    }
    if b.is_ascii_digit() {
        flags |= 0x4;
    }
    if matches!(b, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r') {
        flags |= 0x8;
    }
    if b.is_ascii_punctuation() {
        flags |= 0x10;
    }
    if b < 0x20 || b == 0x7F {
        flags |= 0x20;
    }
    if b == b' ' {
        flags |= 0x40;
    }
    if b.is_ascii_hexdigit() {
        flags |= 0x80;
    }
    if b.is_ascii_alphabetic() {
        flags |= 0x100;
    }
    flags
}

fn parse_long(text: &[u8], base: u32) -> (i64, usize) {
    let mut i = 0;
    while i < text.len() && text[i].is_ascii_whitespace() {
        i += 1;
    }
    let mut negative = false;
    if i < text.len() && (text[i] == b'+' || text[i] == b'-') {
        negative = text[i] == b'-';
        i += 1;
    }
    let mut base = base;
    if (base == 0 || base == 16)
        && i + 1 < text.len()
        && text[i] == b'0'
        && (text[i + 1] | 0x20) == b'x'
    {
        base = 16;
        i += 2;
    } else if base == 0 && i < text.len() && text[i] == b'0' {
        base = 8;
    } else if base == 0 {
        base = 10;
    }
    let start = i;
    let mut value: i64 = 0;
    while i < text.len() {
        let digit = match text[i] {
            b'0'..=b'9' => (text[i] - b'0') as u32,
            b'a'..=b'z' => (text[i] - b'a' + 10) as u32,
            b'A'..=b'Z' => (text[i] - b'A' + 10) as u32,
            _ => break,
        };
        if digit >= base {
            break;
        }
        value = value
            .saturating_mul(base as i64)
            .saturating_add(digit as i64);
        i += 1;
    }
    if i == start {
        return (0, 0);
    }
    (if negative { -value } else { value }, i)
}

fn parse_double(text: &[u8]) -> (f64, usize) {
    let mut i = 0;
    while i < text.len() && text[i].is_ascii_whitespace() {
        i += 1;
    }
    let start = i;
    if i < text.len() && (text[i] == b'+' || text[i] == b'-') {
        i += 1;
    }
    while i < text.len() && text[i].is_ascii_digit() {
        i += 1;
    }
    if i < text.len() && text[i] == b'.' {
        i += 1;
        while i < text.len() && text[i].is_ascii_digit() {
            i += 1;
        }
    }
    if i < text.len() && (text[i] | 0x20) == b'e' {
        let mark = i;
        i += 1;
        if i < text.len() && (text[i] == b'+' || text[i] == b'-') {
            i += 1;
        }
        let digits = i;
        while i < text.len() && text[i].is_ascii_digit() {
            i += 1;
        }
        if i == digits {
            i = mark;
        }
    }
    let value = std::str::from_utf8(&text[start..i])
        .ok()
        .and_then(|s| s.parse::<f64>().ok());
    match value {
        Some(v) => (v, i),
        None => (0.0, 0),
    }
}

/// Seconds since 1970 → broken-down UTC time fields.
fn civil(secs: i64) -> [i32; 9] {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (hour, min, sec) = (
        (rem / 3600) as i32,
        ((rem % 3600) / 60) as i32,
        (rem % 60) as i32,
    );
    // Howard Hinnant's days-from-civil inverse.
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as i32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as i32;
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    let wday = ((days + 4).rem_euclid(7)) as i32;
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let cumulative = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let yday = cumulative[(m - 1) as usize] + d - 1 + if leap && m > 2 { 1 } else { 0 };
    [sec, min, hour, d, m - 1, year - 1900, wday, yday, 0]
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = month;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "__p___mb_cur_max" | "__p__mbctype" | "__p__pctype" | "__doserrno" | "_errno" | "abort"
        | "_endthreadex" => 0,
        "malloc"
        | "_strdup"
        | "_msize"
        | "strlen"
        | "wcslen"
        | "time"
        | "localtime"
        | "gmtime"
        | "mktime"
        | "fclose"
        | "fflush"
        | "clearerr"
        | "_get_osfhandle"
        | "_mbclen"
        | "_ismbcdigit"
        | "_ismbcspace"
        | "_setmbcp"
        | "?set_terminate@@YAP6AXXZP6AXXZ@Z"
        | "?_set_new_handler@@YAP6AHI@ZP6AHI@Z@Z"
        | "toupper"
        | "tolower"
        | "isalpha"
        | "isdigit"
        | "isspace"
        | "isalnum"
        | "isupper"
        | "islower"
        | "isxdigit"
        | "atol"
        | "atof"
        | "_mbsinc"
        | "_strupr"
        | "_strlwr"
        | "_mbsupr"
        | "_mbslwr"
        | "srand"
        | "_close"
        | "fgetc"
        | "_isatty"
        | "_fileno"
        | "ftell"
        | "rewind"
        | "_mbsdup" => 1,
        "realloc" | "calloc" | "_mbschr" | "_mbsrchr" | "_mbsstr" | "_mbspbrk" | "_mbscspn"
        | "_mbsspn" | "_mbsdec" | "_isctype" | "_open_osfhandle" | "_fdopen" | "fgetpos"
        | "fputs" | "strtod" | "_expand" | "strcmp" | "strcpy" | "strcat" | "strchr"
        | "strrchr" | "strstr" | "_stricmp" | "_strcmpi" | "strspn" | "strcspn" | "strpbrk"
        | "fopen" | "_mbscpy" | "_mbscat" | "fsetpos" | "fputc" | "strtok" | "_mbstok" => 2,
        "strtol" | "strtoul" | "fgets" | "fseek" | "_gcvt" | "vsprintf" | "memmove" | "memchr"
        | "strncmp" | "_strnicmp" | "strncat" | "_mbsncpy" | "_mbsnbcpy" | "_mbsncmp"
        | "_mbsnicmp" | "_mbsnbicmp" | "_read" | "_write" | "_lseek" | "_vsnprintf" => 3,
        "fread" | "fwrite" | "strftime" | "_snprintf" => 4,
        "sprintf" | "_beginthread" => 8,
        "_beginthreadex" => 6,
        _ => return None,
    })
}

fn cdecl(value: u32) -> Option<ApiOutcome> {
    Some(ApiOutcome::new(value, 0))
}

/// FILE* layout: we keep the host handle in `_file` (offset 16) and an
/// error/eof flag word in `_flag` (offset 12).
pub(crate) fn file_handle(memory: &mut dyn GuestMemory, stream: u32) -> u32 {
    memory.read_u32(stream + 16).unwrap_or(0)
}

fn new_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> u32 {
    let stream = ctx.shared.borrow_mut().heap.alloc(32).unwrap_or(0);
    if stream != 0 {
        let _ = memory.write_bytes(stream, &[0u8; 32]);
        let _ = memory.write_u32(stream + 16, handle);
    }
    stream
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let t = tables(ctx, memory);
    match name {
        "malloc" => cdecl(ctx.shared.borrow_mut().heap.alloc(args[0]).unwrap_or(0)),
        "calloc" => {
            let size = args[0].saturating_mul(args[1]);
            let address = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
            if address != 0 {
                let _ = memory.fill_bytes(address, 0, size as usize);
            }
            cdecl(address)
        }
        "realloc" => {
            if args[0] == 0 {
                return cdecl(ctx.shared.borrow_mut().heap.alloc(args[1]).unwrap_or(0));
            }
            if args[1] == 0 {
                ctx.shared.borrow_mut().heap.free(args[0]);
                return cdecl(0);
            }
            let old_size = ctx.shared.borrow().heap.size_of(args[0]).unwrap_or(0);
            if ctx.shared.borrow().heap.resize_in_place(args[0], args[1]) {
                return cdecl(args[0]);
            }
            let address = ctx.shared.borrow_mut().heap.alloc(args[1]).unwrap_or(0);
            if address != 0 {
                if let Some(bytes) = memory.read_bytes(args[0], old_size.min(args[1]) as usize) {
                    let _ = memory.write_bytes(address, &bytes);
                }
                ctx.shared.borrow_mut().heap.free(args[0]);
            }
            cdecl(address)
        }
        "_expand" => cdecl(if ctx.shared.borrow().heap.resize_in_place(args[0], args[1]) { args[0] } else { 0 }),
        "_msize" => cdecl(ctx.shared.borrow().heap.size_of(args[0]).unwrap_or(0)),
        "_strdup" | "_mbsdup" => {
            if args[0] == 0 {
                return cdecl(0);
            }
            let text = read_cstr(memory, args[0]);
            let address = ctx
                .shared
                .borrow_mut()
                .heap
                .alloc(text.len() as u32 + 1)
                .unwrap_or(0);
            let _ = write_cstr(memory, address, &text);
            cdecl(address)
        }
        "strlen" => cdecl(read_cstr(memory, args[0]).len() as u32),
        "wcslen" => {
            let mut length = 0u32;
            while let Some(bytes) = memory.read_bytes(args[0] + length * 2, 2) {
                if bytes == [0, 0] || length > 1 << 20 {
                    break;
                }
                length += 1;
            }
            cdecl(length)
        }
        "memmove" => {
            if let Some(bytes) = memory.read_bytes(args[1], (args[2] as usize).min(64 << 20)) {
                let _ = memory.write_bytes(args[0], &bytes);
            }
            cdecl(args[0])
        }
        "memchr" => {
            let bytes = memory
                .read_bytes(args[0], args[2] as usize)
                .unwrap_or_default();
            cdecl(
                bytes
                    .iter()
                    .position(|b| *b == args[1] as u8)
                    .map(|p| args[0] + p as u32)
                    .unwrap_or(0),
            )
        }
        "strcmp" | "_stricmp" | "_strcmpi" => {
            let mut a = read_cstr(memory, args[0]);
            let mut b = read_cstr(memory, args[1]);
            if name != "strcmp" {
                a.make_ascii_lowercase();
                b.make_ascii_lowercase();
            }
            cdecl(crate::win32::cstr_cmp(&a, &b).signum() as u32)
        }
        "strncmp" | "_strnicmp" | "_mbsncmp" | "_mbsnicmp" | "_mbsnbicmp" => {
            let mut a = read_cstr(memory, args[0]);
            let mut b = read_cstr(memory, args[1]);
            a.truncate(args[2] as usize);
            b.truncate(args[2] as usize);
            if name.contains('i') && name != "strncmp" {
                a.make_ascii_lowercase();
                b.make_ascii_lowercase();
            }
            cdecl(crate::win32::cstr_cmp(&a, &b).signum() as u32)
        }
        "strcpy" | "_mbscpy" => {
            let text = read_cstr(memory, args[1]);
            let _ = write_cstr(memory, args[0], &text);
            cdecl(args[0])
        }
        "strcat" | "_mbscat" | "strncat" => {
            let mut text = read_cstr(memory, args[0]);
            let mut tail = read_cstr(memory, args[1]);
            if name == "strncat" {
                tail.truncate(args[2] as usize);
            }
            text.extend_from_slice(&tail);
            let _ = write_cstr(memory, args[0], &text);
            cdecl(args[0])
        }
        "_mbsncpy" | "_mbsnbcpy" => {
            let mut text = read_cstr(memory, args[1]);
            text.truncate(args[2] as usize);
            // Zeros up to the count written in place (#348).
            let _ = memory.write_bytes(args[0], &text);
            let _ = memory.fill_bytes(args[0].wrapping_add(text.len() as u32), 0, (args[2] as usize).saturating_sub(text.len()));
            cdecl(args[0])
        }
        "strchr" | "_mbschr" | "strrchr" | "_mbsrchr" => {
            let text = read_cstr(memory, args[0]);
            let ch = args[1] as u8;
            if ch == 0 {
                return cdecl(args[0] + text.len() as u32);
            }
            let found = if name.contains('r') && name != "strchr" && name != "_mbschr" {
                text.iter().rposition(|b| *b == ch)
            } else {
                text.iter().position(|b| *b == ch)
            };
            cdecl(found.map(|p| args[0] + p as u32).unwrap_or(0))
        }
        "strstr" | "_mbsstr" => {
            let hay = read_cstr(memory, args[0]);
            let needle = read_cstr(memory, args[1]);
            if needle.is_empty() {
                return cdecl(args[0]);
            }
            cdecl(
                hay.windows(needle.len())
                    .position(|w| w == needle.as_slice())
                    .map(|p| args[0] + p as u32)
                    .unwrap_or(0),
            )
        }
        "strspn" | "_mbsspn" | "strcspn" | "_mbscspn" | "strpbrk" | "_mbspbrk" => {
            let text = read_cstr(memory, args[0]);
            let set = read_cstr(memory, args[1]);
            let accept = name.ends_with("spn") && !name.contains('c');
            let position = text.iter().position(|b| set.contains(b) != accept);
            if name.ends_with("pbrk") {
                let p = text.iter().position(|b| set.contains(b));
                return cdecl(p.map(|p| args[0] + p as u32).unwrap_or(0));
            }
            cdecl(position.unwrap_or(text.len()) as u32)
        }
        "strtok" | "_mbstok" => {
            let saved = memory.read_u32(t.strtok).unwrap_or(0);
            let start = if args[0] != 0 { args[0] } else { saved };
            if start == 0 {
                return cdecl(0);
            }
            let text = read_cstr(memory, start);
            let delims = read_cstr(memory, args[1]);
            let Some(begin) = text.iter().position(|b| !delims.contains(b)) else {
                let _ = memory.write_u32(t.strtok, 0);
                return cdecl(0);
            };
            let end = text[begin..]
                .iter()
                .position(|b| delims.contains(b))
                .map(|p| p + begin);
            match end {
                Some(end) => {
                    let _ = memory.write_bytes(start + end as u32, &[0]);
                    let _ = memory.write_u32(t.strtok, start + end as u32 + 1);
                }
                None => {
                    let _ = memory.write_u32(t.strtok, 0);
                }
            }
            cdecl(start + begin as u32)
        }
        "_mbsinc" => cdecl(args[0] + 1),
        "_mbsdec" => cdecl(if args[1] > args[0] { args[1] - 1 } else { 0 }),
        "_mbclen" => cdecl(1),
        "_ismbcdigit" => cdecl((args[0] < 0x100 && (args[0] as u8).is_ascii_digit()) as u32),
        "_ismbcspace" => cdecl((args[0] < 0x100 && (args[0] as u8).is_ascii_whitespace()) as u32),
        "_setmbcp" => cdecl(0),
        "_isctype" => cdecl(ctype_flags(args[0]) & args[1]),
        "toupper" => cdecl((args[0] as u8).to_ascii_uppercase() as u32),
        "tolower" => cdecl((args[0] as u8).to_ascii_lowercase() as u32),
        "isalpha" => cdecl(ctype_flags(args[0]) & 0x103),
        "isdigit" => cdecl(ctype_flags(args[0]) & 0x4),
        "isspace" => cdecl(ctype_flags(args[0]) & 0x8),
        "isalnum" => cdecl(ctype_flags(args[0]) & 0x107),
        "isupper" => cdecl(ctype_flags(args[0]) & 0x1),
        "islower" => cdecl(ctype_flags(args[0]) & 0x2),
        "isxdigit" => cdecl(ctype_flags(args[0]) & 0x80),
        "_strupr" | "_mbsupr" | "_strlwr" | "_mbslwr" => {
            let text = read_cstr(memory, args[0]);
            let converted = if name.contains("upr") {
                text.to_ascii_uppercase()
            } else {
                text.to_ascii_lowercase()
            };
            let _ = memory.write_bytes(args[0], &converted);
            cdecl(args[0])
        }
        "__p___mb_cur_max" => cdecl(t.mb_cur_max),
        "__p__mbctype" => cdecl(t.mbctype),
        "__p__pctype" => cdecl(t.pctype_slot),
        // The calling thread's, shared with the UCRT's functions MSVCRT
        // hands on (#160).
        "__doserrno" => cdecl(crate::win32::ucrt::errno_block(ctx, memory) + 4),
        "_errno" => cdecl(crate::win32::ucrt::errno_block(ctx, memory)),
        "strtol" | "strtoul" | "atol" => {
            let text = read_cstr(memory, args[0]);
            let base = if name == "atol" { 10 } else { args[2] };
            let (value, used) = parse_long(&text, base);
            if name != "atol" && args[1] != 0 {
                let _ = memory.write_u32(args[1], args[0] + used as u32);
            }
            cdecl(if name == "strtoul" {
                value as u32
            } else {
                value.clamp(i32::MIN as i64, i32::MAX as i64) as i32 as u32
            })
        }
        "strtod" | "atof" => {
            let text = read_cstr(memory, args[0]);
            let (value, used) = parse_double(&text);
            if name == "strtod" && args[1] != 0 {
                let _ = memory.write_u32(args[1], args[0] + used as u32);
            }
            // Doubles return in ST(0); the CPU backend loads `fpu_result`.
            ctx.shared.borrow_mut().fpu_result = Some(value);
            cdecl(0)
        }
        "_gcvt" => {
            let value = f64::from_bits((args[0] as u64) | ((args[1] as u64) << 32));
            let digits = args[2] as usize;
            let mut text = format!("{value:.*}", digits.saturating_sub(1).min(17));
            if text.contains('.') {
                while text.ends_with('0') {
                    text.pop();
                }
            }
            let _ = write_cstr(memory, args[3.min(args.len() - 1)], text.as_bytes());
            cdecl(args[2])
        }
        "vsprintf" | "_vsnprintf" => {
            let (buffer, limit, format_va, va_list) = if name == "vsprintf" {
                (args[0], usize::MAX, args[1], args[2])
            } else {
                (
                    args[0],
                    args[1] as usize,
                    args[2],
                    args.get(3).copied().unwrap_or(0),
                )
            };
            let format = read_cstr(memory, format_va);
            let mut text =
                crate::win32::controls::format_printf(memory, &format, &[], Some(va_list));
            if text.len() > limit {
                text.truncate(limit);
            }
            let _ = write_cstr(memory, buffer, &text);
            cdecl(text.len() as u32)
        }
        "sprintf" | "_snprintf" => {
            let (buffer, format_va, rest) = if name == "sprintf" {
                (args[0], args[1], &args[2..])
            } else {
                (args[0], args[2], &args[3..])
            };
            let format = read_cstr(memory, format_va);
            let text = crate::win32::controls::format_printf(memory, &format, rest, None);
            let _ = write_cstr(memory, buffer, &text);
            cdecl(text.len() as u32)
        }
        "time" => {
            let now = crate::win32::clock::now_secs() as u32;
            if args[0] != 0 {
                let _ = memory.write_u32(args[0], now);
            }
            cdecl(now)
        }
        "localtime" | "gmtime" => {
            let secs = memory.read_u32(args[0]).unwrap_or(0) as i64;
            let fields = if name == "gmtime" {
                civil(secs)
            } else {
                let (local, daylight) = crate::win32::clock::api::crt_local(secs);
                let mut fields = civil(local);
                fields[8] = i32::from(daylight);
                fields
            };
            let mut bytes = Vec::new();
            for field in fields {
                bytes.extend_from_slice(&field.to_le_bytes());
            }
            let _ = memory.write_bytes(t.tm, &bytes);
            cdecl(t.tm)
        }
        "mktime" => {
            let bytes = memory
                .read_bytes(args[0], 36)
                .unwrap_or_else(|| vec![0; 36]);
            let v = |i: usize| {
                i32::from_le_bytes([
                    bytes[i * 4],
                    bytes[i * 4 + 1],
                    bytes[i * 4 + 2],
                    bytes[i * 4 + 3],
                ]) as i64
            };
            // A local time, with tm_isdst as given (negative: found out).
            let (year, month) = (v(5) + 1900 + v(4).div_euclid(12), v(4).rem_euclid(12) + 1);
            let days = days_from_civil(year, month, 1) + v(3) - 1;
            let local = days * 86400 + v(2) * 3600 + v(1) * 60 + v(0);
            // MSVCRT's time_t is 32 bits: -1 beyond 2038 too.
            let secs = crate::win32::clock::api::crt_utc(local, v(8) as i32);
            cdecl(if secs > i32::MAX as i64 { u32::MAX } else { secs as u32 })
        }
        "strftime" => {
            let format = read_cstr(memory, args[2]);
            let bytes = memory
                .read_bytes(args[3], 36)
                .unwrap_or_else(|| vec![0; 36]);
            let v = |i: usize| {
                i32::from_le_bytes([
                    bytes[i * 4],
                    bytes[i * 4 + 1],
                    bytes[i * 4 + 2],
                    bytes[i * 4 + 3],
                ])
            };
            let months = [
                "January",
                "February",
                "March",
                "April",
                "May",
                "June",
                "July",
                "August",
                "September",
                "October",
                "November",
                "December",
            ];
            let days = [
                "Sunday",
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
            ];
            let mut out = String::new();
            let mut chars = format.iter().copied().peekable();
            while let Some(c) = chars.next() {
                if c != b'%' {
                    out.push(c as char);
                    continue;
                }
                let mut spec = chars.next().unwrap_or(b'%');
                if spec == b'#' {
                    spec = chars.next().unwrap_or(b'%');
                }
                match spec {
                    b'Y' => out += &(v(5) + 1900).to_string(),
                    b'y' => out += &format!("{:02}", (v(5) + 1900) % 100),
                    b'm' => out += &format!("{:02}", v(4) + 1),
                    b'd' => out += &format!("{:02}", v(3)),
                    b'H' => out += &format!("{:02}", v(2)),
                    b'I' => out += &format!("{:02}", (v(2) + 11) % 12 + 1),
                    b'M' => out += &format!("{:02}", v(1)),
                    b'S' => out += &format!("{:02}", v(0)),
                    b'p' => out += if v(2) < 12 { "AM" } else { "PM" },
                    b'B' => out += months[(v(4).clamp(0, 11)) as usize],
                    b'b' => out += &months[(v(4).clamp(0, 11)) as usize][..3],
                    b'A' => out += days[(v(6).clamp(0, 6)) as usize],
                    b'a' => out += &days[(v(6).clamp(0, 6)) as usize][..3],
                    b'j' => out += &format!("{:03}", v(7) + 1),
                    b'x' => {
                        out += &format!("{:02}/{:02}/{:02}", v(4) + 1, v(3), (v(5) + 1900) % 100)
                    }
                    b'X' => out += &format!("{:02}:{:02}:{:02}", v(2), v(1), v(0)),
                    b'c' => {
                        out += &format!(
                            "{:02}/{:02}/{:02} {:02}:{:02}:{:02}",
                            v(4) + 1,
                            v(3),
                            (v(5) + 1900) % 100,
                            v(2),
                            v(1),
                            v(0)
                        )
                    }
                    b'%' => out.push('%'),
                    _ => {}
                }
            }
            let mut bytes = out.into_bytes();
            if bytes.len() + 1 > args[1] as usize {
                return cdecl(0);
            }
            bytes.truncate(args[1] as usize - 1);
            let _ = write_cstr(memory, args[0], &bytes);
            cdecl(bytes.len() as u32)
        }
        "srand" => {
            ctx.shared.borrow_mut().crt.rand_state = args[0];
            cdecl(0)
        }
        "?set_terminate@@YAP6AXXZP6AXXZ@Z" | "?_set_new_handler@@YAP6AHI@ZP6AHI@Z@Z" => cdecl(0),
        "abort" => Some(ApiOutcome {
            wide: None,
            value: 0,
            arg_count: 0,
            exit_code: Some(3),
        }),
        "_beginthreadex" | "_beginthread" => {
            eprintln!("[crt] {name}: threads are not supported; reporting failure");
            cdecl(0)
        }
        "_endthreadex" => Some(ApiOutcome {
            wide: None,
            value: 0,
            arg_count: 0,
            exit_code: Some(0),
        }),

        // ── stdio over host files ──
        "_open_osfhandle" => cdecl(args[0]),
        "_get_osfhandle" | "_fileno" => cdecl(if name == "_fileno" {
            file_handle(memory, args[0])
        } else {
            args[0]
        }),
        "_fdopen" => cdecl(new_stream(ctx, memory, args[0])),
        "fopen" => {
            let path = read_path(ctx, memory, args[0]);
            let mode = read_cstr(memory, args[1]);
            let write = mode.contains(&b'w') || mode.contains(&b'a') || mode.contains(&b'+');
            let read = mode.contains(&b'r') || mode.contains(&b'+');
            let truncate = mode.contains(&b'w');
            // "a" and "a+": every write at the end, whatever fseek did
            // (#580).
            let append = mode.starts_with(b"a");
            match open_file_with(
                ctx,
                &path,
                read,
                write,
                write && !mode.starts_with(b"r"),
                truncate,
                false,
                append,
            ) {
                Ok(handle) => {
                    if mode.contains(&b'a') {
                        seek_file(ctx, handle, 0, 2);
                    }
                    cdecl(new_stream(ctx, memory, handle))
                }
                // errno and _doserrno from the Win32 error (#160).
                Err(error) => {
                    crate::win32::ucrt::set_dos_error(ctx, memory, error);
                    cdecl(0)
                }
            }
        }
        "fclose" => {
            let handle = file_handle(memory, args[0]);
            close_file(ctx, handle);
            ctx.shared.borrow_mut().heap.free(args[0]);
            cdecl(0)
        }
        "fflush" => cdecl(0),
        "clearerr" => {
            let _ = memory.write_u32(args[0] + 12, 0);
            cdecl(0)
        }
        "fseek" => {
            let handle = file_handle(memory, args[0]);
            cdecl(
                if seek_file(ctx, handle, args[1] as i32 as i64, args[2]).is_some() {
                    0
                } else {
                    u32::MAX
                },
            )
        }
        "ftell" => {
            let handle = file_handle(memory, args[0]);
            cdecl(
                seek_file(ctx, handle, 0, 1)
                    .map(|p| p as u32)
                    .unwrap_or(u32::MAX),
            )
        }
        "rewind" => {
            let handle = file_handle(memory, args[0]);
            seek_file(ctx, handle, 0, 0);
            cdecl(0)
        }
        "fgetpos" => {
            let handle = file_handle(memory, args[0]);
            let position = seek_file(ctx, handle, 0, 1).unwrap_or(0);
            let _ = memory.write_u32(args[1], position as u32);
            let _ = memory.write_u32(args[1] + 4, (position >> 32) as u32);
            cdecl(0)
        }
        "fsetpos" => {
            let handle = file_handle(memory, args[0]);
            let position = memory.read_u32(args[1]).unwrap_or(0);
            seek_file(ctx, handle, position as i64, 0);
            cdecl(0)
        }
        "fread" => {
            let handle = file_handle(memory, args[3]);
            let size = args[1].max(1) as usize;
            let bytes = read_file(ctx, handle, size * args[2] as usize).unwrap_or_default();
            let _ = memory.write_bytes(args[0], &bytes);
            let items = bytes.len() / size;
            if items < args[2] as usize {
                let _ = memory.write_u32(args[3] + 12, 0x10);
            }
            cdecl(items as u32)
        }
        "fwrite" => {
            let handle = file_handle(memory, args[3]);
            let size = args[1].max(1) as usize;
            let bytes = memory
                .read_bytes(args[0], size * args[2] as usize)
                .unwrap_or_default();
            let redirected = ctx.shared.borrow().std_handles[1];
            let written = if handle == 0 && redirected != 0 {
                // Standard output its parent gave it (a pipe, a file).
                write_file(ctx, redirected, &bytes).unwrap_or(0)
            } else if handle == 0 {
                if !crate::win32::console::write_std(ctx, 1, &bytes) {
                    let _ = std::io::stdout().write_all(&bytes);
                }
                bytes.len()
            } else {
                write_file(ctx, handle, &bytes).unwrap_or(0)
            };
            cdecl((written / size) as u32)
        }
        "fgets" => {
            let handle = file_handle(memory, args[2]);
            let mut line = Vec::new();
            while line.len() + 1 < args[1] as usize {
                let Some(byte) = read_file(ctx, handle, 1) else {
                    break;
                };
                let Some(&byte) = byte.first() else { break };
                line.push(byte);
                if byte == b'\n' {
                    break;
                }
            }
            if line.is_empty() {
                return cdecl(0);
            }
            let _ = write_cstr(memory, args[0], &line);
            cdecl(args[0])
        }
        "fgetc" => {
            let handle = file_handle(memory, args[0]);
            cdecl(
                read_file(ctx, handle, 1)
                    .and_then(|b| b.first().copied())
                    .map(|b| b as u32)
                    .unwrap_or(u32::MAX),
            )
        }
        "fputs" | "fputc" => {
            let handle = file_handle(memory, args[1]);
            let bytes = if name == "fputs" {
                read_cstr(memory, args[0])
            } else {
                vec![args[0] as u8]
            };
            write_file(ctx, handle, &bytes);
            cdecl(if name == "fputc" { args[0] & 0xFF } else { 0 })
        }
        "_isatty" => cdecl(0),
        "_close" => {
            close_file(ctx, args[0]);
            cdecl(0)
        }
        "_read" => {
            let bytes = read_file(ctx, args[0], args[2] as usize).unwrap_or_default();
            let _ = memory.write_bytes(args[1], &bytes);
            cdecl(bytes.len() as u32)
        }
        "_write" => {
            let bytes = memory
                .read_bytes(args[1], args[2] as usize)
                .unwrap_or_default();
            cdecl(write_file(ctx, args[0], &bytes).unwrap_or(0) as u32)
        }
        "_lseek" => cdecl(
            seek_file(ctx, args[0], args[1] as i32 as i64, args[2])
                .map(|p| p as u32)
                .unwrap_or(u32::MAX),
        ),
        _ => None,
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
    fn civil_time_round_trips() {
        let secs = 1_700_000_000i64;
        let fields = civil(secs);
        let days = days_from_civil(
            fields[5] as i64 + 1900,
            fields[4] as i64 + 1,
            fields[3] as i64,
        );
        assert_eq!(
            days * 86400 + fields[2] as i64 * 3600 + fields[1] as i64 * 60 + fields[0] as i64,
            secs
        );
    }

    #[test]
    fn full_path_name_keeps_file_namespace_paths() {
        let full = |dir: &str, path: &str| String::from_utf8(full_path_name(dir.as_bytes(), path.as_bytes())).unwrap();
        assert_eq!(full("C:\\", "\\\\?\\C:\\Profile\\storage.sqlite"), "\\\\?\\C:\\Profile\\storage.sqlite");
        assert_eq!(full("C:\\", "\\\\.\\PIPE\\x"), "\\\\.\\PIPE\\x");
        assert_eq!(full("C:\\", "C:\\a\\.\\b\\..\\c.txt"), "C:\\a\\c.txt");
        assert_eq!(full("C:\\Work", "x\\y.txt"), "C:\\Work\\x\\y.txt");
        assert_eq!(full("C:\\Work", "..\\..\\..\\y.txt"), "C:\\y.txt");
        assert_eq!(full("D:\\Work", "\\y.txt"), "D:\\y.txt");
        assert_eq!(full("C:\\", "C:/a/b/"), "C:\\a\\b\\");
        assert_eq!(full("C:\\Work", "."), "C:\\Work");
        assert_eq!(full("C:\\", "C:\\"), "C:\\");
        assert_eq!(full("C:\\", "\\\\server\\share\\a\\..\\b"), "\\\\server\\share\\b");
    }

    #[test]
    fn the_nul_device_reads_empty_and_takes_writes() {
        // Git opens /dev/null (its "nul") at start-up.
        for path in ["nul", "NUL", "C:\\Git\\nul", "\\\\.\\NUL", "nul.txt", "NUL:"] {
            assert!(is_null_device(path.as_bytes()), "{path}");
        }
        for path in ["null", "C:\\nulls\\x", "annul"] {
            assert!(!is_null_device(path.as_bytes()), "{path}");
        }
        let ctx = ApiContext::default();
        let handle = open_file(&ctx, b"nul", true, true, false, false, false).unwrap();
        assert_eq!(write_file(&ctx, handle, b"gone"), Some(4));
        assert_eq!(read_file(&ctx, handle, 16), Some(Vec::new()));
        assert_eq!(seek_file(&ctx, handle, 10, 0), Some(0));
        assert!(close_file(&ctx, handle));
        assert!(!is_null_handle(&ctx, handle));
    }

    #[test]
    fn strtol_handles_bases() {
        assert_eq!(parse_long(b"  -42xyz", 10), (-42, 5));
        assert_eq!(parse_long(b"0x1F", 0), (31, 4));
    }
}

#[cfg(test)]
mod access_tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::security::Sid;

    struct Drive(PathBuf);

    impl Drop for Drive {
        fn drop(&mut self) {
            TEST_DRIVE.with(|d| *d.borrow_mut() = None);
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn drive(tag: &str) -> Drive {
        let root = std::env::temp_dir().join(format!("otw-access-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["WINDOWS/system32/config", "Program Files/Game", "Users/Alice/Documents", "Users/Bob/Documents", "Users/Public", "ProgramData"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("WINDOWS/WIN.INI"), b"[windows]\r\n").unwrap();
        std::fs::write(root.join("WINDOWS/system32/config/SAM"), b"secret").unwrap();
        std::fs::write(root.join("Users/Bob/Documents/diary.txt"), b"bob's").unwrap();
        TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
        Drive(root)
    }

    #[test]
    fn a_test_without_a_drive_gets_the_processs_own_not_the_users() {
        TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        if std::env::var_os("OTW_DRIVE_C").is_some() {
            return;
        }
        let drive = drive_root();
        assert_eq!(drive, std::env::temp_dir().join(format!("otw-lib-tests-{}", std::process::id())));
        assert!(drive.is_dir());
        assert_eq!(drive_root(), drive, "one per process");
        if let Some(home) = std::env::var_os("HOME") {
            assert!(!drive.starts_with(PathBuf::from(home).join(".otw")));
        }
    }

    /// #891: the fonts folder shows OTW's set of fonts, on a host the
    /// files of `fonts/` beside the sources. A program that writes a file
    /// of one of their names there (LibreOffice's installer: its own
    /// Carlito, Caladea, DejaVu and Liberation) or deletes one changes
    /// the drive's file, never OTW's: it wrote over the committed fonts,
    /// and a unit test that read the set afterwards found the installer's
    /// Carlito ("Carlito", not "Carlito Regular").
    #[test]
    fn a_program_writing_into_the_fonts_folder_leaves_otws_own_fonts_alone() {
        let drive = TestDir::drive("fonts-folder");
        let ctx = ApiContext::default();
        let guest = b"C:\\WINDOWS\\Fonts\\DejaVuSans.ttf";
        let own = crate::win32::fonts::db().host_path("DejaVuSans.ttf").expect("in OTW's set");
        let before = std::fs::read(&own).unwrap();
        assert_eq!(resolve(&ctx, guest, FileOp::Read).unwrap(), own, "shown in the fonts folder");
        // Opened to write: the program's own copy, on the drive.
        let mine = resolve(&ctx, guest, FileOp::Write).unwrap();
        assert!(mine != own && mine.starts_with(&*drive), "{}", mine.display());
        assert_eq!(std::fs::read(&mine).unwrap(), before, "a copy of what was there");
        std::fs::write(&mine, b"an installer's font").unwrap();
        // What it wrote is what it reads back; OTW's file is as it was.
        let read = resolve(&ctx, guest, FileOp::Read).unwrap();
        assert_eq!(std::fs::read(read).unwrap(), b"an installer's font");
        assert_eq!(std::fs::read(&own).unwrap(), before);
        // Deleting takes the drive's file, if any; never OTW's.
        assert_ne!(resolve(&ctx, guest, FileOp::Delete).ok(), Some(own.clone()));
        assert_ne!(resolve(&ctx, b"C:\\WINDOWS\\Fonts\\Carlito-Regular.ttf", FileOp::Delete).ok(), crate::win32::fonts::db().host_path("Carlito-Regular.ttf"));
        assert!(own.is_file());
    }

    /// #892: `host_path` is the drive's own file for every path, a font
    /// of OTW's set in the fonts folder too: its callers rename, delete
    /// and mark what they get (moves put off until restart, a broker's
    /// delete, attributes set through a handle). The file OTW shows there
    /// is `shown_path`'s, to read; `shown_only` knows it, and a path that
    /// shows one, until the drive has a file of the name.
    #[test]
    fn host_path_is_the_drives_own_file_never_one_otw_only_shows() {
        let drive = TestDir::drive("fonts-host-path");
        let ctx = ApiContext::default();
        let guest = b"C:\\WINDOWS\\Fonts\\Carlito-Bold.ttf";
        let own = crate::win32::fonts::db().host_path("Carlito-Bold.ttf").expect("in OTW's set");
        let on_drive = host_path(guest).unwrap();
        assert!(on_drive != own && on_drive.starts_with(&*drive), "{}", on_drive.display());
        assert!(!on_drive.exists());
        assert_eq!(shown_path(guest).unwrap(), own);
        assert!(shown_only(&own) && !shown_only(&on_drive));
        assert!(shows_only(guest) && shows_only(b"c:/windows/fonts/carlito-bold.ttf") && shows_only(b"\\\\?\\C:\\WINDOWS\\Fonts\\Carlito-Bold.ttf"));
        assert!(!shows_only(b"C:\\WINDOWS\\Fonts\\not-a-font.ttf") && !shows_only(b"C:\\WINDOWS\\Fonts") && !shows_only(b"C:\\WINDOWS\\WIN.INI"));
        // Reading and listing are of the file shown; every other kind of
        // access is the drive's.
        for op in [FileOp::Read, FileOp::List] {
            assert_eq!(resolve(&ctx, guest, op).unwrap(), own, "{op:?}");
        }
        for op in [FileOp::Delete, FileOp::CreateFolder, FileOp::Write] {
            assert_ne!(resolve(&ctx, guest, op).ok(), Some(own.clone()), "{op:?}");
        }
        // The drive has its own now (the write copied it): shown.
        assert!(on_drive.is_file());
        assert_eq!(shown_path(guest).unwrap(), on_drive);
        assert!(!shows_only(guest));
    }

    /// #933: when the run ends, a drive that showed a host folder says
    /// what it held of its own (the files the program made or changed
    /// there, which go with it) and how to keep such files; nothing when
    /// the program wrote nothing there.
    #[cfg(unix)]
    #[test]
    fn a_drive_that_shows_a_folder_says_what_is_dropped_with_it() {
        let temp = TestDir::new("parting-temp");
        let host = TestDir::new("parting-host");
        ::std::fs::create_dir_all(host.join("Data")).unwrap();
        ::std::fs::write(host.join("SETUP.EXE"), b"MZ").unwrap();
        ::std::fs::write(host.join("Data/a.cab"), b"cab").unwrap();
        ::std::fs::write(host.join("Data/b.cab"), b"cab").unwrap();
        let drive = make_shown_drive(&temp, 'D', &host).unwrap();
        // Read and listed only: links, nothing of its own.
        assert_eq!((drive.own_files(), drive.parting_words()), (0, None));
        // A folder that became the drive's own to hold a new file still
        // holds links to the host's files: one file is the drive's.
        ::std::fs::remove_file(drive.view.join("Data")).unwrap();
        show_folder(&drive.view.join("Data"), &host.join("Data")).unwrap();
        ::std::fs::write(drive.view.join("Data/new.txt"), b"made").unwrap();
        assert_eq!(drive.own_files(), 1);
        let words = drive.parting_words().unwrap();
        assert!(words.contains("held 1 file the program wrote") && words.contains("it is dropped"), "{words}");
        // A copy made to write, and a file in a new folder.
        ::std::fs::remove_file(drive.view.join("SETUP.EXE")).unwrap();
        copy_with_time(&host.join("SETUP.EXE"), &drive.view.join("SETUP.EXE")).unwrap();
        ::std::fs::create_dir_all(drive.view.join("Out/Deep")).unwrap();
        ::std::fs::write(drive.view.join("Out/Deep/log.txt"), b"log").unwrap();
        assert_eq!(drive.own_files(), 3);
        let words = drive.parting_words().unwrap();
        assert!(words.starts_with(&format!("drive D: showed {} and held 3 files the program wrote or changed there; they are dropped", host.display())), "{words}");
        assert!(words.ends_with(&format!("OTW_DRIVE_D={}", host.display())), "{words}");
        let view = drive.view.clone();
        drop(drive);
        assert!(!view.exists());
        assert_eq!(::std::fs::read_dir(host.join("Data")).unwrap().count(), 2, "the folder is as it was");
        assert_eq!(::std::fs::read(host.join("SETUP.EXE")).unwrap(), b"MZ");
    }

    /// #933: what a handle is on is asked of the handle. One opened to
    /// read on a file a drive shows is on the host's file whatever its
    /// path shows later: the drive's own copy (another open wrote), or
    /// nothing (the link was renamed). One opened on the drive's own file
    /// is not.
    #[cfg(unix)]
    #[test]
    fn a_handle_on_a_shown_file_stays_one_when_its_path_becomes_the_drives_own() {
        let _drive = TestDir::drive("onshown-drive");
        let host = TestDir::new("onshown-host");
        ::std::fs::write(host.join("a.txt"), b"host a").unwrap();
        ::std::fs::write(host.join("b.txt"), b"host b").unwrap();
        // (No drive shows a folder yet: nothing is asked of the host.)
        let plain = ::std::fs::File::open(host.join("a.txt")).unwrap();
        assert!(!open_on_shown(&plain));
        let view = TestDir::new("onshown-view");
        test_show_as_drive(b'D', &view, &host);
        let ctx = ApiContext::default();
        let through_link = open_host(&resolve(&ctx, b"D:\\a.txt", FileOp::Read).unwrap(), true, false, false, false, false).unwrap();
        assert!(open_on_shown(&through_link) && open_on_shown(&through_link.try_clone().unwrap()) && shows_only(b"D:\\a.txt"));
        // Another open, to write: the path is the drive's own copy now.
        let mine = resolve(&ctx, b"D:\\a.txt", FileOp::Write).unwrap();
        let own = open_host(&mine, true, true, false, false, false).unwrap();
        assert!(!shows_only(b"D:\\a.txt"), "the path no longer says");
        assert!(open_on_shown(&through_link) && open_on_shown(&through_link.try_clone().unwrap()), "the handle does");
        assert!(!open_on_shown(&own));
        // The link renamed while a handle is on the file it led to.
        let other = open_host(&resolve(&ctx, b"D:\\b.txt", FileOp::Read).unwrap(), true, false, false, false, false).unwrap();
        move_host(&view.join("b.txt"), &view.join("c.txt")).unwrap();
        assert!(!shows_only(b"D:\\b.txt") && open_on_shown(&other));
        TEST_DRIVES.with(|d| d.borrow_mut().clear());
    }

    /// #933: a file that is replaced whole is not copied first. Resolved
    /// in `replacing_whole`, a file a drive shows stays a link (the
    /// folders on the way are the drive's own, as for any change);
    /// `replace_shown` puts an empty file of the drive's own in its place
    /// when the caller is about to write; a read-only one is left and
    /// reported, and nothing is ever written through the link. A caller
    /// that writes what `host_path` gives asks `host_path_to_write`.
    #[cfg(unix)]
    #[test]
    fn a_shown_file_replaced_whole_is_not_copied_first() {
        use ::std::os::unix::fs::PermissionsExt;
        let _drive = TestDir::drive("replacing-drive");
        let host = TestDir::new("replacing-host");
        ::std::fs::create_dir_all(host.join("Data")).unwrap();
        for name in ["Data/big.bin", "Data/locked.bin", "Data/other.bin", "dump.dmp"] {
            ::std::fs::write(host.join(name), format!("the host's {name}")).unwrap();
        }
        ::std::fs::set_permissions(host.join("Data/locked.bin"), ::std::fs::Permissions::from_mode(0o444)).unwrap();
        let view = TestDir::new("replacing-view");
        test_show_as_drive(b'D', &view, &host);
        let ctx = ApiContext::default();
        let is_link = |name: &str| ::std::fs::symlink_metadata(view.join(name)).unwrap().file_type().is_symlink();
        // Resolved to be replaced: the folder is the drive's, the file
        // still the link; outside `replacing_whole` a copy, as before.
        let big = replacing_whole(|| resolve(&ctx, b"D:\\Data\\big.bin", FileOp::Write)).unwrap();
        assert!(!is_link("Data") && is_link("Data/big.bin") && shown_only(&big));
        resolve(&ctx, b"D:\\Data\\other.bin", FileOp::Write).unwrap();
        assert!(!is_link("Data/other.bin"));
        assert_eq!(::std::fs::read(view.join("Data/other.bin")).unwrap(), b"the host's Data/other.bin");
        // Not written while it is the link; then an empty file of the
        // drive's own, which is.
        assert_eq!(open_host(&big, true, true, false, true, false).err(), Some(5));
        assert!(replace_shown(&big));
        assert!(!is_link("Data/big.bin") && !shown_only(&big));
        assert_eq!(::std::fs::read(&big).unwrap(), b"");
        assert_eq!(::std::fs::read_dir(view.join("Data")).unwrap().count(), 3, "nothing left beside it");
        assert!(replace_shown(&big), "the drive's own already");
        assert!(replace_shown(&view.join("Data/none.bin")), "one that is not there is made by the caller");
        // A read-only file is not replaced: left a link, and said so.
        let locked = replacing_whole(|| resolve(&ctx, b"D:\\Data\\locked.bin", FileOp::Write)).unwrap();
        assert!(!replace_shown(&locked) && is_link("Data/locked.bin"));
        // Opened to be emptied (the C runtimes' "w", _lcreat): no copy,
        // the new file is the drive's.
        ::std::fs::write(host.join("Data/w.txt"), b"the host's w").unwrap();
        ::std::os::unix::fs::symlink(host.join("Data/w.txt"), view.join("Data/w.txt")).unwrap();
        let handle = open_file(&ctx, b"D:\\Data\\w.txt", true, true, true, true, false).unwrap();
        assert!(!is_link("Data/w.txt"));
        close_file(&ctx, handle);
        assert_eq!(::std::fs::read(view.join("Data/w.txt")).unwrap(), b"");
        // A writer of its own: the drive's copy, not the host's file.
        let dump = host_path_to_write(b"D:\\dump.dmp").unwrap();
        assert!(!is_link("dump.dmp") && !shown_only(&dump));
        ::std::fs::write(&dump, b"written").unwrap();
        for name in ["Data/big.bin", "Data/locked.bin", "Data/other.bin", "dump.dmp"] {
            assert_eq!(::std::fs::read(host.join(name)).unwrap(), format!("the host's {name}").into_bytes());
        }
        assert_eq!(::std::fs::read(host.join("Data/w.txt")).unwrap(), b"the host's w");
        ::std::fs::set_permissions(host.join("Data/locked.bin"), ::std::fs::Permissions::from_mode(0o644)).unwrap();
        TEST_DRIVES.with(|d| d.borrow_mut().clear());
    }

    /// The byte after the `}` that closes the first `{` of `text`. Braces
    /// in comments, strings and character literals do not count.
    fn block_end(text: &str) -> Option<usize> {
        let b = text.as_bytes();
        let ident = |c: u8| c == b'_' || c.is_ascii_alphanumeric();
        let (mut i, mut depth) = (0, 0usize);
        while i < b.len() {
            match b[i] {
                b'/' if b.get(i + 1) == Some(&b'/') => {
                    while i < b.len() && b[i] != b'\n' {
                        i += 1;
                    }
                    continue;
                }
                b'/' if b.get(i + 1) == Some(&b'*') => {
                    let mut open = 1;
                    i += 2;
                    while i < b.len() && open > 0 {
                        if b[i..].starts_with(b"/*") {
                            open += 1;
                            i += 2;
                        } else if b[i..].starts_with(b"*/") {
                            open -= 1;
                            i += 2;
                        } else {
                            i += 1;
                        }
                    }
                    continue;
                }
                // r"..", r#".."#, br"..": to the same count of `#`.
                b'r' if i == 0 || !ident(b[i - 1]) || (b[i - 1] == b'b' && (i < 2 || !ident(b[i - 2]))) => {
                    let hashes = b[i + 1..].iter().take_while(|c| **c == b'#').count();
                    if b.get(i + 1 + hashes) == Some(&b'"') {
                        let close = format!("\"{}", "#".repeat(hashes));
                        let from = i + 2 + hashes;
                        i = text[from..].find(&close).map_or(b.len(), |at| from + at + close.len());
                        continue;
                    }
                }
                b'"' => {
                    i += 1;
                    while i < b.len() && b[i] != b'"' {
                        i += if b[i] == b'\\' { 2 } else { 1 };
                    }
                }
                // A character ('{', '\'', '\u{7d}'), not a lifetime ('a).
                b'\'' => {
                    if b.get(i + 1) == Some(&b'\\') {
                        i += 3;
                        while i < b.len() && b[i] != b'\'' {
                            i += 1;
                        }
                    } else if let Some(c) = text[i + 1..].chars().next() {
                        if b.get(i + 1 + c.len_utf8()) == Some(&b'\'') {
                            i += 1 + c.len_utf8();
                        }
                    }
                }
                b'{' => depth += 1,
                b'}' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return Some(i + 1);
                    }
                }
                _ => {}
            }
            i += 1;
        }
        None
    }

    /// An attribute line that keeps its item out of every build but a
    /// test's: `#[cfg(test)]`, `#[cfg(all(test, ..))]`. Not
    /// `#[cfg(any(test, ..))]`, which other builds have too.
    fn only_in_tests(line: &str) -> bool {
        let Some(inner) = line.trim().strip_prefix("#[cfg(").and_then(|rest| rest.strip_suffix(")]")) else { return false };
        let Some(all) = inner.strip_prefix("all(").and_then(|rest| rest.strip_suffix(')')) else { return inner == "test" };
        let mut depth = 0;
        let mut parts = all.split(|c| {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            c == ',' && depth == 0
        });
        parts.any(|part| part.trim() == "test")
    }

    /// A test module that a source says is in a file of its own
    /// (`#[cfg(test)] mod name;`), with the `#[path]` given, if any.
    #[derive(Debug, PartialEq)]
    struct TestFile {
        name: String,
        path: Option<String>,
    }

    /// The lines of a source that are not test modules, and the test
    /// modules it declares in other files. A module written in place
    /// (`#[cfg(test)] mod name { .. }`) is left out to its closing brace,
    /// wherever in the file it is; what follows it is kept.
    fn without_tests(text: &str) -> Result<(String, Vec<TestFile>), String> {
        let mut lines: Vec<(usize, &str)> = Vec::new();
        let mut at = 0;
        for line in text.split('\n') {
            lines.push((at, line));
            at += line.len() + 1;
        }
        let (mut code, mut files) = (String::new(), Vec::new());
        let mut i = 0;
        while i < lines.len() {
            let line = lines[i].1;
            if only_in_tests(line) {
                // Past the item's other attributes and comments.
                let (mut j, mut path) = (i + 1, None);
                while let Some(more) = lines.get(j).map(|l| l.1.trim()).filter(|l| l.starts_with("#[") || l.starts_with("//")) {
                    if let Some(given) = more.strip_prefix("#[path = \"").and_then(|rest| rest.strip_suffix("\"]")) {
                        path = Some(given.to_string());
                    }
                    j += 1;
                }
                let item = lines.get(j).map_or("", |l| l.1.trim());
                let item = item.trim_start_matches("pub(crate) ").trim_start_matches("pub(super) ").trim_start_matches("pub ");
                if let Some(rest) = item.strip_prefix("mod ") {
                    let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                    let after = rest[name.len()..].trim_start();
                    if after.starts_with(';') {
                        files.push(TestFile { name, path });
                        i = j + 1;
                        continue;
                    }
                    if after.starts_with('{') {
                        let start = lines[j].0;
                        let end = start + block_end(&text[start..]).ok_or_else(|| format!("the test module `{name}` is not closed"))?;
                        // The line after the one with the closing brace.
                        i = lines.partition_point(|(line, _)| *line < end);
                        continue;
                    }
                }
            }
            code.push_str(line);
            code.push('\n');
            i += 1;
        }
        Ok((code, files))
    }

    /// Every Rust source under `folders` that is not a test's, each
    /// without its test modules. Which files are tests' is what the
    /// sources say (`#[cfg(test)] mod name;`: `name.rs` and all of
    /// `name/`), not what the files are called; one declared and not
    /// found stops the scan, so that nothing is left out by mistake.
    fn non_test_sources(folders: &[&::std::path::Path]) -> Vec<(PathBuf, String)> {
        fn walk(folder: &::std::path::Path, out: &mut Vec<PathBuf>) {
            let mut entries: Vec<PathBuf> = ::std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).collect();
            entries.sort();
            for path in entries {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                if path.is_dir() {
                    // Not sources: build output and the tests' data.
                    if name != "target" && name != "testdata" {
                        walk(&path, out);
                    }
                } else if name.ends_with(".rs") {
                    out.push(path);
                }
            }
        }
        let mut files = Vec::new();
        for folder in folders {
            walk(folder, &mut files);
        }
        let (mut sources, mut tests): (Vec<(PathBuf, String)>, Vec<PathBuf>) = (Vec::new(), Vec::new());
        for path in files {
            let text = ::std::fs::read_to_string(&path).unwrap();
            let (code, declared) = without_tests(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let folder = path.parent().unwrap();
            let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            for TestFile { name, path: given } in declared {
                let (file, inside) = match given {
                    Some(given) => (folder.join(&given), folder.join(&given).with_extension("")),
                    None => {
                        // Beside mod.rs, lib.rs and main.rs; else in the
                        // folder named after the file.
                        let home = if matches!(stem.as_str(), "mod" | "lib" | "main") { folder.to_path_buf() } else { folder.join(&stem) };
                        (home.join(format!("{name}.rs")), home.join(&name))
                    }
                };
                assert!(file.is_file() || inside.join("mod.rs").is_file(), "{}: the file of its test module `{name}` was not found", path.display());
                tests.push(file);
                tests.push(inside);
            }
            sources.push((path, code));
        }
        sources.retain(|(path, _)| !tests.iter().any(|test| path.starts_with(test)));
        sources
    }

    /// The lines of `code` (the file `name`) that write a file in a
    /// function that calls this module's `host_path` (not `host_path_in`,
    /// `host_path_to_write`, nor another type's method of the name): the
    /// file, the function, the line. A function is one of a module or an
    /// impl; what is nested deeper counts with the one around it.
    fn host_path_writers(name: &str, code: &str) -> Vec<(String, String, String)> {
        const WRITES: [&str; 10] =
            ["fs::write(", "File::create(", "OpenOptions::new(", "File::options(", "fs::copy(", "set_permissions(", "set_modified(", "set_times(", "set_len(", "create_new("];
        fn calls_host_path(line: &str) -> bool {
            line.match_indices("host_path(").any(|(at, _)| !line[..at].ends_with(|c: char| c == '.' || c == '_' || c.is_ascii_alphanumeric()))
        }
        let mut found = Vec::new();
        let mut function: Option<(String, Vec<&str>)> = None;
        let mut close = |function: &mut Option<(String, Vec<&str>)>| {
            if let Some((function, lines)) = function.take() {
                if lines.iter().any(|line| calls_host_path(line)) {
                    found.extend(lines.iter().filter(|line| WRITES.iter().any(|w| line.contains(w))).map(|line| (name.to_string(), function.clone(), line.trim().to_string())));
                }
            }
        };
        for line in code.lines() {
            let indent = line.len() - line.trim_start().len();
            let head = line.trim_start().trim_start_matches("pub(crate) ").trim_start_matches("pub(super) ").trim_start_matches("pub ");
            if indent <= 4 && head.starts_with("fn ") {
                close(&mut function);
                let named: String = head[3..].chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                function = Some((named, Vec::new()));
            }
            if let Some((_, body)) = &mut function {
                body.push(line);
            }
        }
        close(&mut function);
        found
    }

    /// #933: `host_path` gives the drive's own folders, but a file there
    /// may still be a link to the host's file on a drive that shows a
    /// host folder; an open refuses to write it (`open_host_with`), code
    /// that writes the path itself would not. The functions that call
    /// `host_path` and write files are these, each with why it cannot
    /// reach such a link. A new one fails here: resolve the path for a
    /// write (`resolve`), ask `host_path_to_write`, or open with
    /// `open_host_with`; then list it. All code that is not a test's is
    /// read (#1175): every file under crates/ and src/ but the test
    /// modules' own, each without the test modules written in it.
    #[test]
    fn a_host_path_is_written_only_by_the_writers_listed() {
        // (file, function, the line that writes): why it is safe.
        const KNOWN: [(&str, &str, &str); 7] = [
            // The font copied to the drive, and the original copied to a
            // virtual store: both targets are under drive C:.
            ("crates/otw-win32-core/src/win32/crt.rs", "resolve_checked", "let _ = std::fs::copy(font, &host);"),
            ("crates/otw-win32-core/src/win32/crt.rs", "resolve_checked", "let _ = std::fs::copy(original, &target);"),
            // KERNEL32's calls: an open handle (SetEndOfFile), and paths
            // resolved for a write (CopyFile after `replace_shown`,
            // GetTempFileName); `host_path` there only asks.
            ("crates/otw-win32-core/src/win32/kernel32.rs", "dispatch", "(Some(file), Some(position)) => file.set_len(position).is_ok(),"),
            ("crates/otw-win32-core/src/win32/kernel32.rs", "dispatch", "let copied = std::fs::copy(&from, &to).is_ok();"),
            ("crates/otw-win32-core/src/win32/kernel32.rs", "dispatch", "let created = std::fs::File::create(&host).map(|_| ());"),
            // Fixed paths of drive C:.
            ("crates/otw-win32-core/src/win32/security/store.rs", "save", "std::fs::write(&path, accounts.serialize()).map_err(|e| e.to_string())?;"),
            ("crates/otw-win32-core/src/win32/netcfg/hosts.rs", "ensure_file", "let _ = std::fs::write(folder.join(\"hosts\"), DEFAULT);"),
        ];
        let root = ::std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let sources = non_test_sources(&[root.join("crates").as_path(), root.join("src").as_path()]);
        assert!(sources.len() > 100, "the sources are at {}", root.display());
        let mut found: Vec<(String, String, String)> = Vec::new();
        for (path, code) in &sources {
            let name = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            found.extend(host_path_writers(&name, code));
        }
        let known: Vec<(String, String, String)> = KNOWN.iter().map(|(file, function, line)| (file.to_string(), function.to_string(), line.to_string())).collect();
        let new: Vec<_> = found.iter().filter(|writer| !known.contains(writer)).collect();
        assert!(new.is_empty(), "code that calls crt::host_path and writes a file itself, not listed (see this test's comment):\n{new:#?}");
        let gone: Vec<_> = known.iter().filter(|writer| !found.contains(writer)).collect();
        assert!(gone.is_empty(), "listed writers that are no longer there (remove them from the list):\n{gone:#?}");
    }

    /// #1175: the guard above reads a file past a test module. One
    /// declared near the top of a file (`#[cfg(test)] mod x_tests;`, as
    /// the split files have them) hides nothing below it; one written in
    /// place is left out to its closing brace and no further.
    #[test]
    fn the_writers_guard_reads_all_of_a_file_but_its_test_modules() {
        let write = "    std::fs::write(crate::win32::crt::host_path(b\"C:\\\\a\"), b\"x\").unwrap();";
        let function = |name: &str| format!("pub fn {name}() {{\n{write}\n}}\n");
        let found = |source: &str| -> Vec<String> {
            let (code, _) = without_tests(source).unwrap();
            host_path_writers("a.rs", &code).into_iter().map(|(_, function, _)| function).collect()
        };
        // Below a declaration, and one with more attributes.
        let declared = ["mod parts;", "#[cfg(test)]", "mod a_tests;", "#[cfg(all(test, unix))]", "#[path = \"other.rs\"]", "pub(crate) mod b_tests;", "", &function("below")].join("\n");
        assert_eq!(found(&declared), ["below"]);
        let (code, files) = without_tests(&declared).unwrap();
        assert_eq!(files, [TestFile { name: "a_tests".into(), path: None }, TestFile { name: "b_tests".into(), path: Some("other.rs".into()) }]);
        assert!(code.contains("mod parts;") && !code.contains("tests") && !code.contains("cfg("), "{code}");
        // In a module written in place: not found, with braces in its
        // strings, characters and comments; what is before and after is.
        let inline = [
            &function("before") as &str,
            "#[cfg(test)]",
            "mod tests {",
            "    const OPEN: (char, &str, &[u8]) = ('{', \"{{ \\\" {\", br#\"{ \" {\"#);",
            "    // { and /* {",
            "    /* { /* { */ { */",
            "    fn held<'a>(x: &'a str) -> &'a str { x }",
            "    #[test]",
            &function("inside"),
            "}",
            &function("after"),
            "    #[cfg(test)]",
            "    mod nested { fn one() { host_path(b\"\"); std::fs::write(\"\", \"\"); } }",
            &function("last"),
        ]
        .join("\n");
        assert_eq!(found(&inline), ["before", "after", "last"]);
        // Only a test's: `any(test, ..)` is in other builds too, and a
        // function that is only a test's is still read.
        let other = ["#[cfg(any(test, feature = \"testing\"))]", "pub mod testing {", &function("helper"), "}", "#[cfg(test)]", &function("alone")].join("\n");
        assert_eq!(found(&other), ["helper", "alone"]);
        assert!(only_in_tests("#[cfg(test)]") && only_in_tests("    #[cfg(all(test, feature = \"std\"))]") && only_in_tests("#[cfg(all(unix, test))]"));
        assert!(!only_in_tests("#[cfg(any(test, unix))]") && !only_in_tests("#[cfg(all(unix, any(x, test, y)))]") && !only_in_tests("#[cfg(not(test))]") && !only_in_tests("#[test]"));
        // A module that does not close is said, not skipped to the end.
        assert!(without_tests("#[cfg(test)]\nmod tests {\n    fn a() {}\n").is_err());
        assert_eq!(block_end("mod a { '}' \"}\" r\"}\" /* } */ {} } rest"), Some(33));
        assert_eq!(block_end("} {"), None);
    }

    /// #1175: every file in every folder is read, but the files the
    /// sources declare as test modules (the file and the folder of the
    /// name), whatever they are called.
    #[test]
    fn the_writers_guard_walks_folders_and_leaves_out_declared_test_files() {
        let dir = TestDir::new("writers-guard");
        let write = "    std::fs::write(host_path(b\"C:\\\\a\"), b\"x\").unwrap();";
        let function = |name: &str| format!("fn {name}() {{\n{write}\n}}\n");
        let files = [
            ("lib.rs", format!("mod user;\n#[cfg(test)]\nmod test_support;\n{}", function("root"))),
            ("test_support.rs", function("support")),
            ("user.rs", format!("#[cfg(test)]\nmod tests;\n#[cfg(test)]\nmod paint_tests;\nmod paint;\n{}", function("user"))),
            ("user/paint.rs", format!("#[cfg(test)]\n#[path = \"elsewhere.rs\"]\nmod named;\n{}", function("paint"))),
            ("user/elsewhere.rs", function("elsewhere")),
            ("user/paint_tests.rs", function("paint_tests")),
            ("user/tests/mod.rs", format!("mod deep;\n{}", function("tests"))),
            ("user/tests/deep.rs", function("deep")),
            // Not declared a test's: read, whatever its name.
            ("user/menu/more_tests.rs", function("undeclared")),
            ("user/menu/deep/mod.rs", format!("#[cfg(test)]\nmod beside;\n{}", function("deepest"))),
            ("user/menu/deep/beside.rs", function("beside")),
            ("user/testdata/sample.rs", function("data")),
            ("user/notes.txt", function("text")),
        ];
        for (name, text) in &files {
            let path = dir.join(name);
            ::std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            ::std::fs::write(path, text).unwrap();
        }
        let mut found: Vec<(String, String)> = Vec::new();
        for (path, code) in non_test_sources(&[&*dir]) {
            let name = path.strip_prefix(&*dir).unwrap().to_string_lossy().replace('\\', "/");
            found.extend(host_path_writers(&name, &code).into_iter().map(|(file, function, _)| (file, function)));
        }
        found.sort();
        let expected = [("lib.rs", "root"), ("user.rs", "user"), ("user/menu/deep/mod.rs", "deepest"), ("user/menu/more_tests.rs", "undeclared"), ("user/paint.rs", "paint")];
        assert_eq!(found, expected.map(|(file, function)| (file.to_string(), function.to_string())));
    }

    /// #894: the folder of a program started from outside drive C: is
    /// shown as drive D: through a folder of the run's own, which holds
    /// links to its entries and is gone after the run, with what the
    /// program wrote; the folder shown is as it was. One a killed run
    /// left is removed by the next.
    #[cfg(unix)]
    #[test]
    fn a_drive_that_shows_a_folder_is_made_for_the_run_and_gone_after_it() {
        let temp = TestDir::new("shown-temp");
        let host = TestDir::new("shown-host");
        ::std::fs::create_dir_all(host.join("Data")).unwrap();
        ::std::fs::write(host.join("SETUP.EXE"), b"MZ").unwrap();
        ::std::fs::write(host.join("Data/a.cab"), b"cab").unwrap();
        // What two runs left: one whose process is gone (no process has
        // the largest id there is), one whose process is there (this
        // test's parent, or the first process).
        let gone = temp.join(format!("otw-drive-D-{}", i32::MAX));
        let parent = ::std::os::unix::process::parent_id();
        let live = temp.join(format!("otw-drive-D-{parent}"));
        for left in [&gone, &live] {
            ::std::fs::create_dir_all(left).unwrap();
            ::std::os::unix::fs::symlink(host.join("SETUP.EXE"), left.join("SETUP.EXE")).unwrap();
        }
        ::std::fs::create_dir_all(temp.join("otw-drive-E-1x")).unwrap();
        let drive = make_shown_drive(&temp, 'D', &host).unwrap();
        assert_eq!(drive.view, temp.join(format!("otw-drive-D-{}", ::std::process::id())));
        assert!(!gone.exists() && live.is_dir() && temp.join("otw-drive-E-1x").is_dir(), "only a run's that is over is removed");
        // The drive's folder: a link to each entry, which reads as it.
        let mut names: Vec<String> = ::std::fs::read_dir(&drive.view).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["Data", "SETUP.EXE"]);
        for name in &names {
            assert!(::std::fs::symlink_metadata(drive.view.join(name)).unwrap().file_type().is_symlink(), "{name}");
        }
        assert_eq!(::std::fs::read(drive.view.join("Data/a.cab")).unwrap(), b"cab");
        // A program wrote a file of its own there; the run ends.
        ::std::fs::write(drive.view.join("made.txt"), b"x").unwrap();
        let view = drive.view.clone();
        drop(drive);
        assert!(!view.exists(), "gone with the run");
        assert_eq!(::std::fs::read(host.join("SETUP.EXE")).unwrap(), b"MZ");
        assert_eq!(::std::fs::read(host.join("Data/a.cab")).unwrap(), b"cab");
        assert_eq!(::std::fs::read_dir(&*host).unwrap().count(), 2, "nothing was put there");
        // A folder shown from inside itself (a program in the temporary
        // folder) holds no link to itself.
        let inside = host.join("view");
        show_folder(&inside, &host).unwrap();
        assert!(!inside.join("view").exists());
        assert!(inside.join("SETUP.EXE").is_file());
    }

    /// #894: a file of the folder a drive shows is on that drive, by any
    /// way of asking: the program's own path (`guest_path_of`), reading,
    /// listing. Changing it gives the drive's own: a folder on the way
    /// becomes a real folder of links, a file opened to write a copy with
    /// the file's time; a file deleted or renamed is not copied first.
    /// `shown_only` and `shows_only` know the host's file until then.
    #[cfg(unix)]
    #[test]
    fn what_a_program_changes_on_a_drive_that_shows_a_folder_is_the_drives_own() {
        let _drive = TestDir::drive("shown-c");
        let host = TestDir::new("shown-own-host");
        let view = TestDir::new("shown-own-view");
        ::std::fs::create_dir_all(host.join("Data/More")).unwrap();
        for name in ["APP.EXE", "Data/a.txt", "Data/b.txt", "Data/More/c.txt"] {
            ::std::fs::write(host.join(name), name).unwrap();
        }
        let old = ::std::time::SystemTime::UNIX_EPOCH + ::std::time::Duration::from_secs(1_000_000_000);
        ::std::fs::File::options().write(true).open(host.join("Data/a.txt")).unwrap().set_modified(old).unwrap();
        assert_eq!(drive_shows(b'D'), None);
        assert!(!shows_only(b"D:\\APP.EXE"));
        test_show_as_drive(b'D', &view, &host);
        let link = |name: &str| ::std::fs::symlink_metadata(view.join(name)).unwrap().file_type().is_symlink();
        assert_eq!(drive_shows(b'd').as_deref(), Some(&*host));
        assert_eq!(drive_letter_root(b'D').as_deref(), Some(&*view));
        assert_ne!(drive_letters() & 1 << 3, 0);
        assert_eq!(drive_shows(b'C'), None);
        // The program's own path, from the host file it was started from
        // and from the drive's link to it.
        assert_eq!(guest_path_of(&host.join("APP.EXE")).unwrap(), b"D:\\APP.EXE");
        assert_eq!(guest_path_of(&view.join("APP.EXE")).unwrap(), b"D:\\APP.EXE");
        assert_eq!(guest_path_of(&host.join("Data/More/c.txt")).unwrap(), b"D:\\Data\\More\\c.txt");
        // Reading and listing change nothing: links all the way.
        let ctx = ApiContext::default();
        for op in [FileOp::Read, FileOp::List] {
            let read = resolve(&ctx, b"d:\\data\\MORE\\C.TXT", op).unwrap();
            assert_eq!(read, view.join("Data/More/c.txt"));
            assert_eq!(::std::fs::read(read).unwrap(), b"Data/More/c.txt");
        }
        assert!(link("Data") && link("APP.EXE"));
        assert!(shows_only(b"D:\\Data\\a.txt") && shows_only(b"\\\\?\\D:\\APP.EXE") && shown_only(&view.join("APP.EXE")) && shown_only(&host.join("Data/a.txt")));
        assert!(!shows_only(b"D:\\Data\\none.txt") && !shows_only(b"C:\\TEMP\\x"));
        // Deleting a file: its folder is the drive's own now, the file's
        // link goes, and nothing was copied.
        let gone = resolve(&ctx, b"D:\\Data\\b.txt", FileOp::Delete).unwrap();
        assert!(!link("Data") && link("Data/b.txt") && link("Data/a.txt") && link("Data/More"));
        ::std::fs::remove_file(gone).unwrap();
        assert!(host.join("Data/b.txt").is_file());
        // Writing: a copy, with the file's bytes and time.
        let mine = resolve(&ctx, b"D:\\Data\\a.txt", FileOp::Write).unwrap();
        assert_eq!(mine, view.join("Data/a.txt"));
        assert!(!link("Data/a.txt"));
        assert_eq!(::std::fs::read(&mine).unwrap(), b"Data/a.txt");
        assert_eq!(::std::fs::metadata(&mine).unwrap().modified().unwrap(), old);
        assert!(!shows_only(b"D:\\Data\\a.txt") && !shown_only(&mine));
        ::std::fs::write(&mine, b"changed").unwrap();
        assert_eq!(::std::fs::read(host.join("Data/a.txt")).unwrap(), b"Data/a.txt");
        // A new file in a folder of the host's, and a new folder.
        let new = resolve(&ctx, b"D:\\Data\\More\\new.txt", FileOp::Write).unwrap();
        assert!(!link("Data/More") && link("Data/More/c.txt"));
        assert!(!shown_only(&new), "{} is the drive's", new.display());
        let folder = resolve(&ctx, b"D:\\Made", FileOp::CreateFolder).unwrap();
        assert_eq!(folder, view.join("Made"));
        // A folder of the host's about to be removed or renamed: the
        // drive's own, with links to what the host's holds.
        resolve(&ctx, b"D:\\Data\\More", FileOp::Delete).unwrap();
        assert!(view.join("Data/More/c.txt").is_file());
        // Moved within the drive: the link moves. Moved off it: a copy,
        // and the drive's entry goes; the host's stays.
        move_host(&view.join("APP.EXE"), &view.join("Data/APP2.EXE")).unwrap();
        assert!(link("Data/APP2.EXE") && !view.join("APP.EXE").exists());
        let out = TestDir::new("shown-own-out");
        move_host(&view.join("Data"), &out.join("Data")).unwrap();
        assert!(!view.join("Data").exists());
        for (name, bytes) in [("a.txt", &b"changed"[..]), ("APP2.EXE", b"APP.EXE"), ("More/c.txt", b"Data/More/c.txt")] {
            assert!(::std::fs::symlink_metadata(out.join("Data").join(name)).unwrap().is_file(), "{name}");
            assert_eq!(::std::fs::read(out.join("Data").join(name)).unwrap(), bytes);
        }
        // The host folder: every file as it was, nothing more.
        for name in ["APP.EXE", "Data/a.txt", "Data/b.txt", "Data/More/c.txt"] {
            assert_eq!(::std::fs::read(host.join(name)).unwrap(), name.as_bytes(), "{name}");
        }
        assert_eq!(::std::fs::metadata(host.join("Data/a.txt")).unwrap().modified().unwrap(), old);
        assert_eq!(::std::fs::read_dir(host.join("Data")).unwrap().count(), 3);
        assert_eq!(::std::fs::read_dir(host.join("Data/More")).unwrap().count(), 1);
    }

    #[test]
    fn a_folder_opens_for_listing_on_every_host() {
        // #398: a sandbox's broker opens the folder FindFirstFile lists
        // (NtOpenFile, FILE_DIRECTORY_FILE) as a host file; a Windows host
        // refused it without FILE_FLAG_BACKUP_SEMANTICS.
        let dir = TestDir::new("open-folder");
        std::fs::create_dir_all(dir.join("fonts")).unwrap();
        assert!(open_host(&dir.join("fonts"), true, false, false, false, false).is_ok());
        assert!(open_host(&dir.join("fonts"), false, false, false, false, false).is_ok());
        assert_eq!(open_host(&dir.join("none"), true, false, false, false, false).err(), Some(2));
    }

    #[test]
    fn a_tests_folder_goes_when_the_test_ends_passed_or_failed() {
        // #190: passed.
        let dir = TestDir::drive("testdir-passed");
        let path = dir.to_path_buf();
        assert!(path.is_dir());
        assert_eq!(drive_root(), path);
        drop(dir);
        assert!(!path.exists());
        assert_ne!(drive_root(), path, "no longer drive C:");
        // Failed: the panic unwinds through the guard.
        let made = ::std::cell::RefCell::new(None);
        let failed = ::std::panic::catch_unwind(::std::panic::AssertUnwindSafe(|| {
            let dir = TestDir::new("testdir-failed");
            *made.borrow_mut() = Some(dir.to_path_buf());
            std::fs::write(dir.join("file"), b"x").unwrap();
            panic!("a failing assertion");
        }));
        assert!(failed.is_err());
        assert!(!made.into_inner().expect("made").exists());
    }

    #[test]
    fn two_tests_folders_of_the_same_name_are_their_own() {
        // #600: two shell tests both named their fixture "tasks"; with one
        // folder for the name, the second emptied the first's drive C:
        // (its task file gone, the logon task never ran).
        let first = TestDir::new("testdir-same");
        std::fs::write(first.join("task"), b"x").unwrap();
        let second = TestDir::new("testdir-same");
        assert_ne!(first.to_path_buf(), second.to_path_buf());
        assert!(first.join("task").is_file(), "the second did not empty the first");
        drop(second);
        assert!(first.join("task").is_file(), "nor did it remove the first as it went");
    }

    #[test]
    fn a_kept_folder_goes_with_the_tests_thread() {
        // #190: a helper's folder lives as long as the test's thread
        // (libtest runs each test on one of its own), pass or fail.
        let passed = ::std::thread::spawn(|| TestDir::drive("testdir-kept").kept()).join().unwrap();
        assert!(!passed.exists());
        let (tx, rx) = ::std::sync::mpsc::channel();
        let failed = ::std::thread::spawn(move || {
            let path = TestDir::new("testdir-kept-failed").kept();
            tx.send(path.clone()).unwrap();
            assert!(path.is_dir());
            panic!("a failing assertion");
        })
        .join();
        assert!(failed.is_err());
        assert!(!rx.recv().unwrap().exists());
    }

    fn alice() -> Token {
        Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), true, "C:\\Users\\Alice", false)
    }

    fn context(token: Token) -> ApiContext {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = token;
        ctx
    }

    /// 64-bit Windows' file system redirector for a 32-bit program
    /// (#37): `System32` is `SysWOW64` (but for a few folders) and
    /// `Sysnative` the 64-bit system folder.
    #[test]
    fn a_32_bit_programs_system32_is_syswow64() {
        let path = |p: &str| wow64_path(p.as_bytes()).map(|p| String::from_utf8(p).unwrap());
        assert_eq!(path("C:\\WINDOWS\\System32\\msvcp140.dll").as_deref(), Some("C:\\WINDOWS\\SysWOW64\\msvcp140.dll"));
        assert_eq!(path("c:\\windows\\SYSTEM32").as_deref(), Some("C:\\WINDOWS\\SysWOW64"));
        assert_eq!(path("C:\\WINDOWS\\system32\\drivers\\etc\\hosts"), None);
        assert_eq!(path("C:\\WINDOWS\\system32\\spool\\x"), None);
        assert_eq!(path("C:\\WINDOWS\\system32\\drivers\\x.sys").as_deref(), Some("C:\\WINDOWS\\SysWOW64\\drivers\\x.sys"));
        assert_eq!(path("C:\\WINDOWS\\Sysnative\\cmd.exe").as_deref(), Some("C:\\WINDOWS\\SYSTEM\\cmd.exe"));
        assert_eq!(path("C:\\WINDOWS\\System32x\\a"), None);
        assert_eq!(path("C:\\WINDOWS\\SYSTEM\\a.dll"), None);
        let other = |p: &str| other_system_folder(p.as_bytes()).map(|p| String::from_utf8(p).unwrap());
        assert_eq!(other("C:\\WINDOWS\\SysWOW64\\a.dll").as_deref(), Some("C:\\WINDOWS\\SYSTEM\\a.dll"));
        assert_eq!(other("c:\\windows\\system\\a.dll").as_deref(), Some("C:\\WINDOWS\\SysWOW64\\a.dll"));
        assert_eq!(other("C:\\WINDOWS\\SysWOW64\\sub\\a.dll"), None);
        assert_eq!(other("C:\\WINDOWS\\SYSTEM32\\a.dll"), None);
    }

    /// A 32-bit program under WOW64 opens SysWOW64's file by its System32
    /// path, and a 32-bit system file a drive kept in `SYSTEM` from before
    /// SysWOW64 (or a Windows 95 program's look in `SYSTEM` for one in
    /// SysWOW64) is still found; a 64-bit file there is not taken for it.
    #[test]
    fn a_32_bit_program_finds_its_system_files_in_either_folder() {
        let drive = drive("wow64-files");
        for dir in ["WINDOWS/SYSTEM", "WINDOWS/SysWOW64", "WINDOWS/system32"] {
            std::fs::create_dir_all(drive.0.join(dir)).unwrap();
        }
        std::fs::write(drive.0.join("WINDOWS/SysWOW64/new32.dll"), b"MZ").unwrap();
        std::fs::write(drive.0.join("WINDOWS/SYSTEM/old32.dll"), b"MZ").unwrap();
        std::fs::write(drive.0.join("WINDOWS/system32/real.dll"), b"MZ").unwrap();
        // A PE32+ image (PE header at 0x40, optional header magic 0x20B).
        let mut x64 = vec![0u8; 0x60];
        x64[..2].copy_from_slice(b"MZ");
        x64[0x3C] = 0x40;
        x64[0x40..0x44].copy_from_slice(b"PE\0\0");
        x64[0x58..0x5A].copy_from_slice(&0x20Bu16.to_le_bytes());
        std::fs::write(drive.0.join("WINDOWS/SYSTEM/only64.dll"), &x64).unwrap();
        let ctx = context(Token::legacy());
        ctx.shared.borrow_mut().needs_nt = true;
        // The drive's system folder is `system32`, as drive() makes it: a
        // second `System32` beside it was a different folder on Linux (which
        // one a lookup took depended on the order the folder listed) and the
        // same one on the Mac. Paths are compared without case: on a
        // case-insensitive host file system a path in the guest's case
        // already names the file, and the lookup keeps that spelling. And
        // with one separator: a Windows host's path joins its parts with
        // `\` where the test's own uses `/`.
        let fold = |p: std::path::PathBuf| p.to_string_lossy().to_lowercase().replace('\\', "/");
        let found = |ctx: &ApiContext, p: &str| resolve(ctx, p.as_bytes(), FileOp::Read).ok().filter(|h| h.exists()).map(fold);
        assert_eq!(found(&ctx, "C:\\WINDOWS\\System32\\new32.dll"), Some(fold(drive.0.join("WINDOWS/SysWOW64/new32.dll"))));
        assert_eq!(found(&ctx, "C:\\WINDOWS\\SysWOW64\\old32.dll"), Some(fold(drive.0.join("WINDOWS/SYSTEM/old32.dll"))));
        assert_eq!(found(&ctx, "C:\\WINDOWS\\System32\\old32.dll"), Some(fold(drive.0.join("WINDOWS/SYSTEM/old32.dll"))));
        assert_eq!(found(&ctx, "C:\\WINDOWS\\SysWOW64\\only64.dll"), None);
        assert_eq!(found(&ctx, "C:\\WINDOWS\\System32\\real.dll"), None);
        // Writing is not redirected to the other folder.
        assert_eq!(resolve(&ctx, b"C:\\WINDOWS\\SysWOW64\\old32.dll", FileOp::Write).map(fold).unwrap(), fold(drive.0.join("WINDOWS/SysWOW64/old32.dll")));
        // Past the redirector (Windows Installer's writes): the path itself.
        assert_eq!(resolve_unredirected(&ctx, b"C:\\WINDOWS\\System32\\real.dll", FileOp::Read).map(fold).unwrap(), fold(drive.0.join("WINDOWS/system32/real.dll")));
        // A Windows 95 program: no System32 redirection; its SYSTEM shows
        // SysWOW64's 32-bit files.
        let old = context(Token::legacy());
        assert_eq!(found(&old, "C:\\WINDOWS\\System32\\real.dll"), Some(fold(drive.0.join("WINDOWS/system32/real.dll"))));
        assert_eq!(found(&old, "C:\\WINDOWS\\SYSTEM\\new32.dll"), Some(fold(drive.0.join("WINDOWS/SysWOW64/new32.dll"))));
        // A 64-bit program: neither.
        let x64 = context(Token::legacy());
        x64.shared.borrow_mut().x64 = true;
        assert_eq!(found(&x64, "C:\\WINDOWS\\SYSTEM\\new32.dll"), None);
        assert_eq!(found(&x64, "C:\\WINDOWS\\System32\\real.dll"), Some(fold(drive.0.join("WINDOWS/system32/real.dll"))));
    }

    #[test]
    fn a_search_of_a_folder_finds_its_dots_first() {
        // #482: as on Windows, "." and ".." come first in a folder (not a
        // drive's root), so an empty folder is found: LibreOffice took
        // ERROR_FILE_NOT_FOUND from FindFirstFile(empty\*.*) for a folder
        // it could not open, and did not start.
        let drive = drive("dots");
        std::fs::create_dir_all(drive.0.join("ProgramData/empty")).unwrap();
        std::fs::write(drive.0.join("ProgramData/a.txt"), b"x").unwrap();
        let ctx = context(alice());
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| crate::win32::kernel32::dispatch(&ctx, memory, name, args).unwrap().value;
        let list = |memory: &mut crate::win32::nt6::testing::Sparse, pattern: &str| {
            memory.write_bytes(0x1000, format!("{pattern}\0").as_bytes());
            let handle = call(memory, "FindFirstFileA", &[0x1000, 0x2000]);
            let mut names = Vec::new();
            if handle != u32::MAX {
                loop {
                    let name = String::from_utf8(crate::win32::read_cstr(memory, 0x2000 + 44)).unwrap();
                    let directory = memory.read_u32(0x2000).unwrap() & 0x10 != 0;
                    names.push(format!("{name}{}", if directory { "\\" } else { "" }));
                    if call(memory, "FindNextFileA", &[handle, 0x2000]) == 0 {
                        break;
                    }
                }
                call(memory, "FindClose", &[handle]);
            }
            names
        };
        assert_eq!(list(&mut memory, "C:\\ProgramData\\empty\\*.*"), [".\\", "..\\"]);
        assert_eq!(list(&mut memory, "C:\\ProgramData\\*"), [".\\", "..\\", "a.txt", "empty\\"]);
        assert_eq!(list(&mut memory, "C:\\ProgramData\\*.txt"), ["a.txt"], "a pattern the dots do not match");
        assert!(list(&mut memory, "C:\\ProgramData\\empty\\*.txt").is_empty());
        assert_eq!(ctx.shared.borrow().last_error, 2);
        assert!(!list(&mut memory, "C:\\*").contains(&".\\".to_string()), "none in a drive's root");
        // A file is no folder: no dots in it, and the search fails with
        // ERROR_DIRECTORY. NSIS's IfFileExists "file\*.*" (its test for a
        // folder) found them, and Firefox's installer copied nothing.
        assert!(list(&mut memory, "C:\\ProgramData\\a.txt\\*.*").is_empty());
        assert_eq!(ctx.shared.borrow().last_error, 267);
        assert_eq!(crate::win32::kernel32::dot_entries(b"C:\\"), Vec::<&[u8]>::new());
        assert_eq!(crate::win32::kernel32::dot_entries(b"C:\\x"), [b".".as_slice(), b"..".as_slice()]);
    }

    #[test]
    fn a_search_lists_its_folder_once() {
        // FindNextFile listed the whole folder again on each call: 4,600
        // entries of a Windows disk's System32 took minutes.
        let drive = drive("find");
        for i in 0..5 {
            std::fs::write(drive.0.join(format!("ProgramData/f{i}.txt")), b"x").unwrap();
        }
        std::fs::write(drive.0.join("ProgramData/other.dat"), b"x").unwrap();
        let ctx = context(alice());
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        memory.write_bytes(0x1000, b"C:\\ProgramData\\f*.txt\0");
        let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| crate::win32::kernel32::dispatch(&ctx, memory, name, args).unwrap().value;
        let found = |memory: &mut crate::win32::nt6::testing::Sparse| String::from_utf8(crate::win32::read_cstr(memory, 0x2000 + 44)).unwrap();
        let handle = call(&mut memory, "FindFirstFileA", &[0x1000, 0x2000]);
        assert_ne!(handle, u32::MAX);
        let mut names = vec![found(&mut memory)];
        // What the search found stays found (no listing again): the files
        // going away now does not change it.
        for i in 0..5 {
            std::fs::remove_file(drive.0.join(format!("ProgramData/f{i}.txt"))).unwrap();
        }
        while call(&mut memory, "FindNextFileA", &[handle, 0x2000]) == 1 {
            names.push(found(&mut memory));
        }
        assert_eq!(names, ["f0.txt", "f1.txt", "f2.txt", "f3.txt", "f4.txt"]);
        assert_eq!(ctx.shared.borrow().last_error, 18, "ERROR_NO_MORE_FILES");
        assert_eq!(call(&mut memory, "FindClose", &[handle]), 1);
        assert_eq!(call(&mut memory, "FindNextFileA", &[handle, 0x2000]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 6, "ERROR_INVALID_HANDLE");
    }

    #[test]
    fn every_open_goes_through_the_token() {
        let drive = drive("open");
        let ctx = context(alice());
        // Reading the system is fine; changing it, and anything of Bob's, is not.
        assert!(open_file(&ctx, b"C:\\WINDOWS\\WIN.INI", true, false, false, false, false).is_ok());
        assert_eq!(open_file(&ctx, b"C:\\WINDOWS\\WIN.INI", true, true, false, false, false), Err(5));
        assert_eq!(open_file(&ctx, b"c:\\users\\bob\\documents\\DIARY.TXT", true, false, false, false, false), Err(5));
        assert_eq!(open_file(&ctx, b"C:\\WINDOWS\\system32\\config\\SAM", true, false, false, false, false), Err(5));
        // Relative paths and `..` do not get around it.
        ctx.shared.borrow_mut().current_dir = b"C:\\Users\\Alice".to_vec();
        assert_eq!(open_file(&ctx, b"..\\Bob\\Documents\\diary.txt", true, false, false, false, false), Err(5));
        assert!(open_file(&ctx, b"Documents\\mine.txt", true, true, true, true, false).is_ok());
        assert!(drive.0.join("Users/Alice/Documents/mine.txt").exists());
        // Shared places are everyone's.
        assert!(open_file(&ctx, b"C:\\ProgramData\\app.ini", true, true, true, true, false).is_ok());
        assert!(open_file(&ctx, b"C:\\Users\\Public\\note.txt", true, true, true, true, false).is_ok());
        // The legacy user (the Linux runner) may change the system, but
        // not open the account store.
        let legacy = context(Token::legacy());
        assert!(open_file(&legacy, b"C:\\WINDOWS\\WIN.INI", true, true, false, false, false).is_ok());
        assert_eq!(open_file(&legacy, b"C:\\WINDOWS\\SYSTEM32\\CONFIG\\SAM", true, false, false, false, false), Err(5));
        assert_eq!(host_path_in(&legacy, b"C:\\WINDOWS\\system32\\config\\SAM"), None);
        assert_eq!(legacy.shared.borrow().last_error, 5);
    }

    #[test]
    fn old_programs_write_their_own_copy_of_win_ini() {
        let drive = drive("virtual");
        let mut token = alice();
        token.virtualized = true;
        let ctx = context(token);
        let handle = open_file(&ctx, b"C:\\WINDOWS\\WIN.INI", true, true, false, false, false).unwrap();
        // The original's contents were copied before the program wrote.
        assert_eq!(read_file(&ctx, handle, 100).unwrap(), b"[windows]\r\n");
        write_file(&ctx, handle, b"[mine]\r\n").unwrap();
        close_file(&ctx, handle);
        let store = drive.0.join("Users/Alice/AppData/Local/VirtualStore/WINDOWS/WIN.INI");
        assert!(std::fs::read(&store).unwrap().starts_with(b"[windows]"));
        assert_eq!(std::fs::read(drive.0.join("WINDOWS/WIN.INI")).unwrap(), b"[windows]\r\n", "the real file is untouched");
        // Reads now see the copy; a new file there is the program's too.
        assert_eq!(resolve(&ctx, b"C:\\WINDOWS\\WIN.INI", FileOp::Read).unwrap(), store);
        assert!(open_file(&ctx, b"C:\\Program Files\\Game\\scores.dat", true, true, true, true, false).is_ok());
        assert!(drive.0.join("Users/Alice/AppData/Local/VirtualStore/Program Files/Game/scores.dat").exists());
        assert!(virtual_dir(&ctx, b"C:\\Program Files\\Game").is_some());
        // Executables are refused, not redirected.
        assert_eq!(open_file(&ctx, b"C:\\Program Files\\Game\\GAME.EXE", true, true, true, true, false), Err(5));
    }

    #[test]
    fn paths_are_spelled_as_stored() {
        let _drive = drive("spell");
        let (_, stored) = translate(b"c:\\program files\\GAME\\..\\game\\x.dat").unwrap();
        assert_eq!(stored, "C:\\Program Files\\Game\\x.dat");
    }

    #[test]
    fn a_name_is_looked_up_before_the_callers_rights_are_checked() {
        // #162: Windows finds the file first; one that is not there is
        // "not found" also where the caller could not touch it.
        let drive = drive("lookup");
        std::fs::write(drive.0.join("Program Files/Game/GAME.EXE"), b"MZ").unwrap();
        let ctx = context(alice());
        let missing = b"C:\\Program Files\\Game\\stale.lock".as_slice();
        assert_eq!(resolve(&ctx, missing, FileOp::Delete), Err(2), "ERROR_FILE_NOT_FOUND");
        assert_eq!(resolve(&ctx, b"C:\\Program Files\\Gone\\stale.lock", FileOp::Delete), Err(3), "ERROR_PATH_NOT_FOUND");
        assert_eq!(resolve(&ctx, b"C:\\Program Files\\Game\\GAME.EXE", FileOp::Delete), Err(5), "there: denied");
        // Reading another user's file.
        assert_eq!(resolve(&ctx, b"c:\\users\\bob\\documents\\none.txt", FileOp::Read), Err(2));
        assert_eq!(resolve(&ctx, b"c:\\users\\bob\\documents\\diary.txt", FileOp::Read), Err(5));
        // Making a file there is denied; a folder that is there is "already
        // there", one that is not is denied.
        assert_eq!(resolve(&ctx, missing, FileOp::Write), Err(5));
        assert_eq!(resolve(&ctx, b"C:\\Program Files\\Gone\\new.txt", FileOp::Write), Err(3));
        assert_eq!(resolve(&ctx, b"C:\\Program Files\\Game", FileOp::CreateFolder), Err(183));
        assert_eq!(resolve(&ctx, b"C:\\Program Files\\New", FileOp::CreateFolder), Err(5));
        // Writing one that must be there (opening it, not making it).
        assert_eq!(resolve_existing(&ctx, missing, FileOp::Write), Err(2));
        assert_eq!(resolve_existing(&ctx, b"C:\\Program Files\\Game\\GAME.EXE", FileOp::Write), Err(5));
        assert_eq!(open_file(&ctx, missing, true, true, false, false, false), Err(2));
        assert_eq!(open_file(&ctx, missing, true, true, true, false, false), Err(5));
        assert_eq!(open_file(&ctx, missing, true, false, false, false, false), Err(2));
        // What may be done still finds the file (or not) as before.
        assert!(resolve(&ctx, b"C:\\Users\\Alice\\Documents\\none.txt", FileOp::Delete).is_ok());
    }

    #[test]
    fn lookup_errors_by_operation() {
        let drive = drive("lookup-ops");
        let file = drive.0.join("WINDOWS/WIN.INI");
        let folder = drive.0.join("WINDOWS");
        let missing = drive.0.join("WINDOWS/none.ini");
        let deep = drive.0.join("WINDOWS/none/none.ini");
        for op in [FileOp::Read, FileOp::List, FileOp::Delete] {
            assert_eq!(lookup_error(&missing, op, false), Some(2), "{op:?}");
            assert_eq!(lookup_error(&deep, op, false), Some(3), "{op:?}");
            assert_eq!(lookup_error(&file, op, false), None, "{op:?}");
        }
        assert_eq!(lookup_error(&missing, FileOp::Write, false), None, "making it: the denial stands");
        assert_eq!(lookup_error(&missing, FileOp::Write, true), Some(2));
        assert_eq!(lookup_error(&deep, FileOp::Write, false), Some(3));
        assert_eq!(lookup_error(&file, FileOp::Write, true), None);
        assert_eq!(lookup_error(&folder, FileOp::CreateFolder, false), Some(183));
        assert_eq!(lookup_error(&missing, FileOp::CreateFolder, false), None);
        assert_eq!(lookup_error(&deep, FileOp::CreateFolder, false), Some(3));
    }

    #[test]
    fn fopen_to_append_writes_at_the_end_whatever_fseek_did() {
        // #580: "a" and "a+" write every time at the end of the file.
        let drive = drive("append");
        std::fs::write(drive.0.join("log.txt"), b"x").unwrap();
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let _ = memory.write_bytes(0x1000, b"C:\\log.txt\0");
        let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, name, args).unwrap().value;
        for (mode, line) in [(&b"a\0"[..], b"1\0"), (b"a+\0", b"2\0")] {
            let _ = memory.write_bytes(0x1100, mode);
            let stream = call(&mut memory, "fopen", &[0x1000, 0x1100]);
            assert_ne!(stream, 0);
            assert_eq!(call(&mut memory, "fseek", &[stream, 0, 0]), 0);
            let _ = memory.write_bytes(0x1200, line);
            call(&mut memory, "fputs", &[0x1200, stream]);
            call(&mut memory, "fclose", &[stream]);
        }
        assert_eq!(std::fs::read(drive.0.join("log.txt")).unwrap(), b"x12");
    }
}

/// Paths are Unicode end to end (#706): a W function's whole, an A
/// function's through the code page, OTW's own calls' in UTF-8; for
/// 32- and 64-bit programs, as their imports call the functions.
#[cfg(test)]
mod unicode_paths {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    use crate::win32::{nt6::testing::Sparse, unicode, ApiContext, GuestMemory};

    const TURTLE: &str = "Żółw ąę 🐢 漢字.txt";
    const ARG: u32 = 0x0001_0000;
    const ARG2: u32 = 0x0001_4000;
    const OUT: u32 = 0x0002_0000;

    /// A program of either width, with a drive C: of its own.
    struct Program {
        ctx: ApiContext,
        memory: Sparse,
        x64: bool,
        root: std::path::PathBuf,
    }

    impl Program {
        fn new(tag: &str, x64: bool) -> Self {
            let root = super::TestDir::drive(&format!("unipath-{tag}-{}", if x64 { 64 } else { 32 })).kept();
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            Self { ctx, memory: Sparse::new(if x64 { 8 } else { 4 }), x64, root }
        }

        /// The program's call of `name`, as its import makes it.
        fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
            let import = ImportName::ByName(name.into());
            let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
            SystemCalls::call(&self.ctx, &mut self.memory, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
        }

        fn kernel32(&mut self, name: &str, args: &[u32]) -> u32 {
            self.call("KERNEL32.dll", name, args)
        }

        fn wide(&mut self, va: u32, text: &str) -> u32 {
            unicode::write_wide(&mut self.memory, va, &text.encode_utf16().collect::<Vec<_>>(), true);
            va
        }

        fn ansi(&mut self, va: u32, bytes: &[u8]) -> u32 {
            let _ = self.memory.write_bytes(va, &[bytes, &[0]].concat());
            va
        }

        fn read_wide(&mut self, va: u32) -> String {
            String::from_utf16_lossy(&unicode::read_wstr(&mut self.memory, va))
        }

        fn error(&self) -> u32 {
            self.ctx.shared.borrow().last_error
        }

        /// The names a W search of `pattern` finds.
        fn find_wide(&mut self, pattern: &str) -> Vec<String> {
            let pattern = self.wide(ARG, pattern);
            let handle = self.kernel32("FindFirstFileW", &[pattern, OUT]);
            assert_ne!(handle, u32::MAX, "FindFirstFileW: error {}", self.error());
            let mut names = vec![self.read_wide(OUT + 44)];
            while self.kernel32("FindNextFileW", &[handle, OUT]) != 0 {
                names.push(self.read_wide(OUT + 44));
            }
            self.kernel32("FindClose", &[handle]);
            names
        }

        /// The names an A search of `pattern` finds (code-page bytes).
        fn find_ansi(&mut self, pattern: &[u8]) -> Vec<Vec<u8>> {
            let pattern = self.ansi(ARG, pattern);
            let handle = self.kernel32("FindFirstFileA", &[pattern, OUT]);
            assert_ne!(handle, u32::MAX, "FindFirstFileA: error {}", self.error());
            let mut names = vec![crate::win32::read_cstr(&mut self.memory, OUT + 44)];
            while self.kernel32("FindNextFileA", &[handle, OUT]) != 0 {
                names.push(crate::win32::read_cstr(&mut self.memory, OUT + 44));
            }
            self.kernel32("FindClose", &[handle]);
            names
        }
    }

    fn both(test: impl Fn(Program)) {
        for x64 in [false, true] {
            test(Program::new("t", x64));
        }
    }

    #[test]
    fn a_w_program_makes_lists_renames_copies_and_deletes_files_with_any_name() {
        both(|mut p| {
            std::fs::create_dir_all(p.root.join("UNI")).unwrap();
            // CreateFileW: the file has its name whole on the disk.
            let path = p.wide(ARG, &format!("C:\\UNI\\{TURTLE}"));
            let file = p.kernel32("CreateFileW", &[path, 0x4000_0000, 0, 0, 2, 0x80, 0]);
            assert_ne!(file, u32::MAX, "CreateFileW: error {}", p.error());
            p.kernel32("CloseHandle", &[file]);
            assert!(p.root.join("UNI").join(TURTLE).is_file(), "{:?}", std::fs::read_dir(p.root.join("UNI")).unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>());
            // Opened again in another case of its letters, as Windows does.
            let upper = p.wide(ARG, &format!("C:\\UNI\\{}", TURTLE.to_uppercase()));
            let again = p.kernel32("CreateFileW", &[upper, 0x8000_0000, 1, 0, 3, 0x80, 0]);
            assert_ne!(again, u32::MAX, "opened by its capitals: error {}", p.error());
            p.kernel32("CloseHandle", &[again]);
            // FindFirstFileW lists it whole; a pattern with its letters finds it.
            assert_eq!(p.find_wide("C:\\UNI\\*.txt"), vec![TURTLE.to_string()]);
            assert_eq!(p.find_wide("C:\\UNI\\?ółw*"), vec![TURTLE.to_string()], "'?' is a character");
            assert_eq!(p.find_wide("C:\\UNI\\ŻÓŁW*"), vec![TURTLE.to_string()], "in any case");
            let path = p.wide(ARG, &format!("C:\\UNI\\{TURTLE}"));
            assert_eq!(p.kernel32("GetFileAttributesW", &[path]), 0x20);
            // MoveFileW, CopyFileW, DeleteFileW.
            let (from, to) = (p.wide(ARG, &format!("C:\\UNI\\{TURTLE}")), p.wide(ARG2, "C:\\UNI\\Zażółć.txt"));
            assert_eq!(p.kernel32("MoveFileW", &[from, to]), 1, "error {}", p.error());
            assert!(p.root.join("UNI/Zażółć.txt").is_file());
            let (from, to) = (p.wide(ARG, "C:\\UNI\\Zażółć.txt"), p.wide(ARG2, "C:\\UNI\\コピー.txt"));
            assert_eq!(p.kernel32("CopyFileW", &[from, to, 1]), 1, "error {}", p.error());
            assert!(p.root.join("UNI/コピー.txt").is_file());
            let gone = p.wide(ARG, "C:\\UNI\\Zażółć.txt");
            assert_eq!(p.kernel32("DeleteFileW", &[gone]), 1);
            assert!(!p.root.join("UNI/Zażółć.txt").exists());
            // CreateDirectoryW, SetCurrentDirectoryW, GetCurrentDirectoryW:
            // the length in UTF-16 units, as Windows counts it.
            let folder = p.wide(ARG, "C:\\UNI\\Katalog Łódź");
            assert_eq!(p.kernel32("CreateDirectoryW", &[folder, 0]), 1);
            assert!(p.root.join("UNI/Katalog Łódź").is_dir());
            assert_eq!(p.kernel32("SetCurrentDirectoryW", &[folder]), 1, "error {}", p.error());
            let length = p.kernel32("GetCurrentDirectoryW", &[260, OUT]);
            assert_eq!(p.read_wide(OUT), "C:\\UNI\\Katalog Łódź");
            assert_eq!(length, "C:\\UNI\\Katalog Łódź".encode_utf16().count() as u32);
            assert_eq!(p.kernel32("GetCurrentDirectoryW", &[5, OUT]), length + 1, "too small: the room it needs");
            // GetFullPathNameW of a relative name: whole, its file part.
            let name = p.wide(ARG, "żółw.txt");
            let length = p.kernel32("GetFullPathNameW", &[name, 260, OUT, OUT + 0x1000]);
            assert_eq!(p.read_wide(OUT), "C:\\UNI\\Katalog Łódź\\żółw.txt");
            assert_eq!(length, 28);
            let part = p.memory.read_u32(OUT + 0x1000).unwrap();
            assert_eq!(p.read_wide(part), "żółw.txt");
            // GetTempFileNameW in it.
            let (dir, prefix) = (p.wide(ARG, "C:\\UNI\\Katalog Łódź"), p.wide(ARG2, "żół"));
            assert_eq!(p.kernel32("GetTempFileNameW", &[dir, prefix, 0x1234, OUT]), 0x1234);
            assert_eq!(p.read_wide(OUT), "C:\\UNI\\Katalog Łódź\\żół1234.TMP");
            let root = p.wide(ARG, "C:\\");
            assert_eq!(p.kernel32("SetCurrentDirectoryW", &[root]), 1);
            let folder = p.wide(ARG, "C:\\UNI\\Katalog Łódź");
            assert_eq!(p.kernel32("RemoveDirectoryW", &[folder]), 1);
            assert!(!p.root.join("UNI/Katalog Łódź").exists());
            // LoadLibraryW finds a DLL by its Unicode name (this one is no
            // DLL: ERROR_BAD_EXE_FORMAT, not ERROR_MOD_NOT_FOUND).
            std::fs::write(p.root.join("UNI/Żółw 🐢.dll"), b"not a program").unwrap();
            let dll = p.wide(ARG, "C:\\UNI\\Żółw 🐢.dll");
            assert_eq!(p.kernel32("LoadLibraryW", &[dll]), 0);
            assert_eq!(p.error(), 193, "found by its name");
        });
    }

    /// IDLIST.EXE and IDLIST32.EXE's `unicode_files` (idlist.c until #1048,
    /// #706) step by step, without the programs: a file named in Polish, a
    /// folder in Polish and Japanese made the current one, a file named
    /// with an emoji written relative to it, found by pattern, sized,
    /// renamed to a Japanese name, copied back, read by its name in other
    /// capitals, a DLL named with an emoji found by LoadLibraryExW, the
    /// folder's name to an A caller, and all of it deleted.
    #[test]
    fn idlist_guest_unicode_files_steps() {
        const ZOLW: &str = "Żółw ąę.txt";
        const UNI_DIR: &str = "C:\\OTW\\IDLTEST\\Zażółć 漢字";
        const UNI_FILE: &str = "gęślą 🐢.txt";
        const UNI_MOVED: &str = "コピー.txt";
        const DLL: &str = "🐢 żółw.dll";
        const TEXT: &[u8] = "Zażółć".as_bytes();
        both(|mut p| {
            std::fs::create_dir_all(p.root.join("OTW/IDLTEST")).unwrap();
            let write_file = |p: &mut Program, path: &str, text: &[u8]| {
                let path = p.wide(ARG, path);
                let file = p.kernel32("CreateFileW", &[path, 0x4000_0000, 0, 0, 2, 0x80, 0]);
                assert_ne!(file, u32::MAX, "CreateFileW: error {}", p.error());
                let _ = p.memory.write_bytes(ARG2, text);
                assert_eq!(p.kernel32("WriteFile", &[file, ARG2, text.len() as u32, OUT, 0]), 1);
                assert_eq!(p.memory.read_u32(OUT), Some(text.len() as u32));
                p.kernel32("CloseHandle", &[file]);
            };
            let attributes = |p: &mut Program, path: &str| {
                let path = p.wide(ARG, path);
                p.kernel32("GetFileAttributesW", &[path])
            };
            write_file(&mut p, &format!("C:\\OTW\\IDLTEST\\{ZOLW}"), b"x");
            assert!(p.find_wide("C:\\OTW\\IDLTEST\\*").contains(&ZOLW.to_string()), "FindFirstFileW lists it whole");
            let folder = p.wide(ARG, UNI_DIR);
            assert_eq!(p.kernel32("CreateDirectoryW", &[folder, 0]), 1);
            assert_eq!(attributes(&mut p, UNI_DIR), 0x10, "GetFileAttributesW of the folder");
            let folder = p.wide(ARG, UNI_DIR);
            assert_eq!(p.kernel32("SetCurrentDirectoryW", &[folder]), 1);
            let length = p.kernel32("GetCurrentDirectoryW", &[260, OUT]);
            assert_eq!((p.read_wide(OUT).as_str(), length), (UNI_DIR, UNI_DIR.encode_utf16().count() as u32));
            // An emoji's name, relative to the folder.
            write_file(&mut p, UNI_FILE, TEXT);
            let name = p.wide(ARG, UNI_FILE);
            let length = p.kernel32("GetFullPathNameW", &[name, 260, OUT, OUT + 0x1000]);
            let whole = format!("{UNI_DIR}\\{UNI_FILE}");
            assert_eq!((p.read_wide(OUT), length), (whole.clone(), whole.encode_utf16().count() as u32));
            let part = p.memory.read_u32(OUT + 0x1000).unwrap();
            assert_eq!(p.read_wide(part), UNI_FILE);
            assert!(p.find_wide(&format!("{UNI_DIR}\\*.txt")).contains(&UNI_FILE.to_string()));
            assert!(p.find_wide("?ę*").contains(&UNI_FILE.to_string()), "'?' in a pattern is one character");
            let name = p.wide(ARG, UNI_FILE);
            assert_eq!(p.kernel32("GetFileAttributesExW", &[name, 0, OUT]), 1);
            assert_eq!(p.memory.read_u32(OUT + 32), Some(10), "GetFileAttributesExW: its size");
            // MoveFileW to a Japanese name, CopyFileW back.
            let (from, to) = (p.wide(ARG, UNI_FILE), p.wide(ARG2, UNI_MOVED));
            assert_eq!(p.kernel32("MoveFileW", &[from, to]), 1, "error {}", p.error());
            assert_eq!(attributes(&mut p, UNI_FILE), u32::MAX);
            assert_ne!(attributes(&mut p, UNI_MOVED), u32::MAX, "it is there by its new name only");
            let (from, to) = (p.wide(ARG, UNI_MOVED), p.wide(ARG2, UNI_FILE));
            assert_eq!(p.kernel32("CopyFileW", &[from, to, 1]), 1, "error {}", p.error());
            // Read back by its name in other capitals.
            let upper = p.wide(ARG, "コピー.TXT");
            let file = p.kernel32("CreateFileW", &[upper, 0x8000_0000, 1, 0, 3, 0, 0]);
            assert_ne!(file, u32::MAX, "error {}", p.error());
            assert_eq!(p.kernel32("ReadFile", &[file, OUT, 31, OUT + 0x100, 0]), 1);
            assert_eq!(p.memory.read_u32(OUT + 0x100), Some(10));
            assert_eq!(p.memory.read_bytes(OUT, 10).unwrap(), TEXT, "CreateFileW reads it back");
            p.kernel32("CloseHandle", &[file]);
            // A DLL named with an emoji is found by its name (this one is
            // no program: ERROR_BAD_EXE_FORMAT, not ERROR_MOD_NOT_FOUND).
            std::fs::write(p.root.join("OTW/IDLTEST/Zażółć 漢字").join(DLL), b"not a program").unwrap();
            let dll = p.wide(ARG, DLL);
            assert_eq!(p.kernel32("LoadLibraryExW", &[dll, 0, 2]), 0);
            assert_eq!(p.error(), 193, "LoadLibraryExW finds a DLL named with an emoji");
            // An A caller: '?' for what the code page lacks.
            assert!(p.kernel32("GetCurrentDirectoryA", &[260, OUT]) > 0);
            assert_eq!(crate::win32::read_cstr(&mut p.memory, OUT), b"C:\\OTW\\IDLTEST\\Zaz\xF3lc ??");
            for name in [UNI_FILE, UNI_MOVED, DLL] {
                let name = p.wide(ARG, name);
                assert_eq!(p.kernel32("DeleteFileW", &[name]), 1, "DeleteFileW: error {}", p.error());
            }
            let out = p.wide(ARG, "C:\\OTW");
            assert_eq!(p.kernel32("SetCurrentDirectoryW", &[out]), 1);
            let folder = p.wide(ARG, UNI_DIR);
            assert_eq!(p.kernel32("RemoveDirectoryW", &[folder]), 1, "error {}", p.error());
            assert_eq!(attributes(&mut p, UNI_DIR), u32::MAX, "the folder is gone");
        });
    }

    #[test]
    fn an_a_program_gives_and_gets_paths_in_its_code_page() {
        both(|mut p| {
            std::fs::create_dir_all(p.root.join("UNI")).unwrap();
            std::fs::write(p.root.join("UNI").join("Żółw.txt"), b"x").unwrap();
            // "café" in Windows-1252: é is 0xE9, the file's name is "café".
            let path = p.ansi(ARG, b"C:\\UNI\\caf\xe9.txt");
            let file = p.kernel32("CreateFileA", &[path, 0x4000_0000, 0, 0, 2, 0x80, 0]);
            assert_ne!(file, u32::MAX, "CreateFileA: error {}", p.error());
            p.kernel32("CloseHandle", &[file]);
            assert!(p.root.join("UNI/café.txt").is_file());
            // FindFirstFileA: names in the code page, a best fit or '?' for
            // what it lacks (#707): Żółw as Zólw.
            let mut names = p.find_ansi(b"C:\\UNI\\*.txt");
            names.sort();
            assert_eq!(names, vec![b"Z\xf3lw.txt".to_vec(), b"caf\xe9.txt".to_vec()]);
            // GetCurrentDirectoryA and GetFullPathNameA in a folder named
            // in the code page.
            std::fs::create_dir_all(p.root.join("UNI/Füße")).unwrap();
            let folder = p.ansi(ARG, b"C:\\UNI\\F\xfc\xdfe");
            assert_eq!(p.kernel32("SetCurrentDirectoryA", &[folder]), 1, "error {}", p.error());
            assert_eq!(p.kernel32("GetCurrentDirectoryA", &[260, OUT]), 11);
            assert_eq!(crate::win32::read_cstr(&mut p.memory, OUT), b"C:\\UNI\\F\xfc\xdfe");
            let name = p.ansi(ARG, b"\xe9t\xe9.txt");
            assert_eq!(p.kernel32("GetFullPathNameA", &[name, 260, OUT, 0]), 19);
            assert_eq!(crate::win32::read_cstr(&mut p.memory, OUT), b"C:\\UNI\\F\xfc\xdfe\\\xe9t\xe9.txt");
            // A W program in the same folder sees it whole.
            assert_eq!(p.kernel32("GetCurrentDirectoryW", &[260, OUT]), 11);
            assert_eq!(p.read_wide(OUT), "C:\\UNI\\Füße");
        });
    }

    #[test]
    fn module_file_names_are_whole_to_w_callers_and_in_the_code_page_to_a_ones() {
        both(|mut p| {
            p.ctx.shared.borrow_mut().program_path = "C:\\Programy\\Żółw\\app.exe".as_bytes().to_vec();
            assert_eq!(p.kernel32("GetModuleFileNameW", &[0, OUT, 260]), 24);
            assert_eq!(p.read_wide(OUT), "C:\\Programy\\Żółw\\app.exe");
            // Cut to the buffer, NUL included, and ERROR_INSUFFICIENT_BUFFER.
            assert_eq!(p.kernel32("GetModuleFileNameW", &[0, OUT, 5]), 5);
            assert_eq!(p.read_wide(OUT), "C:\\P");
            assert_eq!(p.error(), 122);
            assert_eq!(p.kernel32("GetModuleFileNameA", &[0, OUT, 260]), 24);
            assert_eq!(crate::win32::read_cstr(&mut p.memory, OUT), b"C:\\Programy\\Z\xf3lw\\app.exe");
        });
    }

    #[test]
    fn otw_s_own_calls_give_a_functions_paths_in_utf8() {
        // The shell, a W function: what they hand an A function is UTF-8,
        // whole; a call of the program's made meanwhile (a call back into
        // it) is in the code page again, and after it OTW's is UTF-8 still.
        let p = Program::new("own", false);
        let mut memory = Sparse::new(4);
        let _ = memory.write_bytes(ARG, &[TURTLE.as_bytes(), &[0]].concat());
        assert!(!super::paths_utf8(&p.ctx, &memory), "a call of no one's: the program's");
        {
            let _own = super::PathText::utf8(&p.ctx, memory.current_thread());
            assert_eq!(super::read_path(&p.ctx, &mut memory, ARG), TURTLE.as_bytes());
            assert_eq!(super::path_out(&p.ctx, &memory, TURTLE.as_bytes()), TURTLE.as_bytes());
            {
                let _program = super::PathText::code_page(&p.ctx, memory.current_thread());
                // (Each half of a surrogate pair a '?', as WideCharToMultiByte gives it.)
                assert_eq!(super::path_out(&p.ctx, &memory, "é🐢".as_bytes()), b"\xe9??");
                assert_eq!(super::path_in(&p.ctx, &memory, b"\xe9".to_vec()), "é".as_bytes());
            }
            assert!(super::paths_utf8(&p.ctx, &memory));
        }
        assert!(!super::paths_utf8(&p.ctx, &memory));
        // CreateFileA called by OTW (dispatch_with_memory) with UTF-8.
        let file = crate::win32::dispatch_with_memory(&p.ctx, &mut memory, "KERNEL32.dll", &ImportName::ByName("CreateFileA".into()), &[ARG, 0x4000_0000, 0, 0, 2, 0x80, 0], 0).unwrap().value;
        assert_ne!(file, u32::MAX);
        assert!(p.root.join(TURTLE).is_file());
    }

    /// The program runs as "Łukasz Żółw", whose folder Windows-1252 cannot
    /// say all of.
    fn polish_user(p: &Program) {
        use crate::win32::security::{Sid, Token};
        p.ctx.shared.borrow_mut().token = Token::user("Łukasz Żółw", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\Łukasz Żółw", false);
    }

    fn narrow_at(p: &mut Program, va: u32) -> Vec<u8> {
        crate::win32::read_cstr(&mut p.memory, va)
    }

    /// #783: the A environment functions give a value in the code page
    /// with best fits, its length in its bytes, and read a program's names
    /// and values through the code page, as Windows does.
    #[test]
    fn the_a_environment_functions_go_through_the_code_page() {
        both(|mut p| {
            polish_user(&p);
            let name = p.ansi(ARG, b"USERPROFILE");
            assert_eq!(p.kernel32("GetEnvironmentVariableA", &[name, OUT, 260]), 20);
            assert_eq!(narrow_at(&mut p, OUT), b"C:\\Users\\Lukasz Z\xF3lw");
            assert_eq!(p.kernel32("GetEnvironmentVariableA", &[name, OUT, 20]), 21, "too small: the room needed");
            let wide_name = p.wide(ARG2, "USERPROFILE");
            assert_eq!(p.kernel32("GetEnvironmentVariableW", &[wide_name, OUT, 260]), 20);
            assert_eq!(p.read_wide(OUT), "C:\\Users\\Łukasz Żółw", "the W function's whole");
            // A name and a value in Windows-1252: XÉ=café.
            let (name, value) = (p.ansi(ARG, b"X\xC9"), p.ansi(ARG2, b"caf\xE9"));
            assert_eq!(p.kernel32("SetEnvironmentVariableA", &[name, value]), 1);
            let wide_name = p.wide(ARG2 + 0x100, "XÉ");
            assert_eq!(p.kernel32("GetEnvironmentVariableW", &[wide_name, OUT, 260]), 4);
            assert_eq!(p.read_wide(OUT), "café");
            assert_eq!(p.kernel32("GetEnvironmentVariableA", &[name, OUT, 260]), 4, "the A name found");
            assert_eq!(narrow_at(&mut p, OUT), b"caf\xE9");
            // ExpandEnvironmentStringsA: its source from the code page, the
            // text back in it (the length with the NUL).
            let source = p.ansi(ARG, b"%X\xC9%\\%USERPROFILE%");
            assert_eq!(p.kernel32("ExpandEnvironmentStringsA", &[source, OUT, 260]), 26);
            assert_eq!(narrow_at(&mut p, OUT), b"caf\xE9\\C:\\Users\\Lukasz Z\xF3lw");
            // GetEnvironmentStringsA's block too.
            let block = p.kernel32("GetEnvironmentStringsA", &[]);
            let bytes = p.memory.read_bytes(block, 4096).unwrap();
            assert!(bytes.windows(32).any(|w| w == b"USERPROFILE=C:\\Users\\Lukasz Z\xF3lw"), "{bytes:?}");
        });
    }

    /// #783: the C library's getenv gives the code page's form of a value
    /// (best fits), `_wgetenv` the value whole; a narrow name is in the
    /// code page.
    #[test]
    fn getenv_gives_the_code_page_and_wgetenv_the_whole_value() {
        both(|mut p| {
            polish_user(&p);
            let dll = if p.x64 { "ucrtbase.dll" } else { "msvcrt.dll" };
            let name = p.ansi(ARG, b"USERPROFILE");
            let value = p.call(dll, "getenv", &[name]);
            assert_eq!(narrow_at(&mut p, value), b"C:\\Users\\Lukasz Z\xF3lw");
            let wide_name = p.wide(ARG2, "USERPROFILE");
            let value = p.call(dll, "_wgetenv", &[wide_name]);
            assert_eq!(p.read_wide(value), "C:\\Users\\Łukasz Żółw");
            let (name, value) = (p.ansi(ARG, b"X\xC9"), p.ansi(ARG2, b"caf\xE9"));
            assert_eq!(p.kernel32("SetEnvironmentVariableA", &[name, value]), 1);
            let value = p.call(dll, "getenv", &[name]);
            assert_eq!(narrow_at(&mut p, value), b"caf\xE9");
        });
    }

    /// #782: SPI_SETDESKWALLPAPER and SPI_GETDESKWALLPAPER give a W
    /// caller the picture's path whole, an A caller its code-page form.
    #[test]
    fn a_w_caller_sets_and_reads_a_wallpaper_path_whole() {
        both(|mut p| {
            std::fs::create_dir_all(p.root.join("Tapety")).unwrap();
            let picture = std::fs::read(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("binaries/test-images/base420.jpg")).unwrap();
            std::fs::write(p.root.join("Tapety").join("Żółw.jpg"), picture).unwrap();
            let path = p.wide(ARG, "C:\\Tapety\\Żółw.jpg");
            assert_eq!(p.call("USER32.dll", "SystemParametersInfoW", &[0x14, 0, path, 0]), 1, "SPI_SETDESKWALLPAPER");
            assert_eq!(p.call("USER32.dll", "SystemParametersInfoW", &[0x73, 260, OUT, 0]), 1, "SPI_GETDESKWALLPAPER");
            assert_eq!(p.read_wide(OUT), "C:\\Tapety\\Żółw.jpg");
            assert_eq!(p.call("USER32.dll", "SystemParametersInfoW", &[0x73, 5, OUT, 0]), 1);
            assert_eq!(p.read_wide(OUT), "C:\\T", "what fits");
            assert_eq!(p.call("USER32.dll", "SystemParametersInfoA", &[0x73, 260, OUT, 0]), 1);
            assert_eq!(narrow_at(&mut p, OUT), b"C:\\Tapety\\Z\xF3lw.jpg");
        });
    }

    #[test]
    fn the_c_library_s_wide_functions_take_any_name_and_narrow_ones_the_code_page() {
        both(|mut p| {
            let dll = if p.x64 { "ucrtbase.dll" } else { "msvcrt.dll" };
            // _wfopen makes the file by its name whole; _wstat finds it.
            let (path, mode) = (p.wide(ARG, &format!("C:\\{TURTLE}")), p.wide(ARG2, "w"));
            let stream = p.call(dll, "_wfopen", &[path, mode]);
            assert_ne!(stream, 0, "_wfopen");
            p.call(dll, "fclose", &[stream]);
            assert!(p.root.join(TURTLE).is_file());
            // fopen's narrow path is in the code page.
            let (path, mode) = (p.ansi(ARG, b"C:\\na\xefve.txt"), p.ansi(ARG2, b"w"));
            let stream = p.call(dll, "fopen", &[path, mode]);
            assert_ne!(stream, 0, "fopen");
            p.call(dll, "fclose", &[stream]);
            assert!(p.root.join("naïve.txt").is_file());
        });
    }

    #[test]
    fn wsprintfw_makes_a_path_of_any_characters() {
        // A program building a path with wsprintfW (IDLIST, #706): the
        // emoji and the Japanese came out as '?'.
        both(|mut p| {
            let (format, folder, name) = (p.wide(ARG, "%s\\%s|%-4s|%.2s|%c%S"), p.wide(ARG2, "C:\\Zażółć 漢字"), p.wide(ARG2 + 0x100, "gęś 🐢.txt"));
            let (short, narrow) = (p.wide(ARG2 + 0x200, "ż"), p.ansi(ARG2 + 0x300, b"caf\xe9"));
            let length = p.call("USER32.dll", "wsprintfW", &[OUT, format, folder, name, short, name, 0x0142, narrow, 0]);
            let expected = "C:\\Zażółć 漢字\\gęś 🐢.txt|ż   |gę|łcafé";
            assert_eq!(p.read_wide(OUT), expected);
            assert_eq!(length, expected.encode_utf16().count() as u32);
        });
    }

    #[test]
    fn names_match_in_any_case_of_any_letter() {
        use crate::win32::kernel32::wildcard_match;
        assert!(otw_fs::filesystem::same_name("ŻÓŁW.TXT", "żółw.txt"));
        assert!(otw_fs::filesystem::same_name("ПРИВЕТ", "привет"));
        assert!(!otw_fs::filesystem::same_name("żółw", "zolw"));
        assert!(wildcard_match("*.TXT".as_bytes(), "Żółw.txt".as_bytes()));
        assert!(wildcard_match("?ÓŁW.*".as_bytes(), "żółw.txt".as_bytes()));
        assert!(wildcard_match("🐢?".as_bytes(), "🐢x".as_bytes()), "a character beyond the BMP is one character");
        assert!(!wildcard_match("??ółw.txt".as_bytes(), "żółw.txt".as_bytes()));
    }
}
