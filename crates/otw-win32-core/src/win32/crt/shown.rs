//! A host folder shown as a drive: links to its entries, and the drive's own copy of what a program changes (#894).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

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
pub(super) fn any_shown_drive() -> bool {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() && TEST_DRIVES.with(|d| d.borrow().iter().any(|(.., shown)| shown.is_some())) {
        return true;
    }
    !shown_folders().is_empty()
}

/// The drives that only show a host folder: letter, the drive's own
/// folder, the folder shown.
pub(super) fn shown_drives() -> Vec<(u8, PathBuf, PathBuf)> {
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
    pub(super) view: PathBuf,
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

/// The host folder to show as the drive of a program started from
/// `program_folder` (the folder its .exe is in): that folder, or the one
/// above it when it is a `bin` folder. A program packed with a `bin`
/// folder (Qt's `qt.conf` says `Prefix = ..`, GLib takes the folder above
/// `bin` as its installation folder) reads its files beside `bin`, in
/// `..\qml`, `..\share`, `..\lib`: on Windows they are there. With `bin`
/// itself as the drive's root, `D:\..` is `D:\` and they were not, and
/// Audacity 4 stayed on its splash screen: QML's "module QtQuick.Window
/// is not installed" (#2205). The program then starts as `D:\bin\...`.
#[cfg(feature = "std")]
pub fn program_drive_folder(program_folder: &std::path::Path) -> PathBuf {
    let is_bin = program_folder.file_name().is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("bin"));
    match program_folder.parent() {
        // (Never a whole disk's root: `/bin`.)
        Some(parent) if is_bin && parent.parent().is_some() => parent.to_path_buf(),
        _ => program_folder.to_path_buf(),
    }
}

/// [`show_as_drive`]'s folder for the drive, made in `temp`.
#[cfg(all(feature = "std", unix))]
pub(super) fn make_shown_drive(temp: &std::path::Path, letter: char, folder: &std::path::Path) -> ::std::io::Result<ShownDrive> {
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
pub(super) fn in_shown_folder(host: &std::path::Path) -> bool {
    let drives = shown_drives();
    if drives.is_empty() {
        return false;
    }
    // (One that is not there yet is where its folder is.)
    let real = host.canonicalize().ok().or_else(|| Some(host.parent()?.canonicalize().ok()?.join(host.file_name()?)));
    let Some(real) = real else { return false };
    // A drive's own folder inside the folder shown (drive C:'s, when the
    // program was started from a folder that holds it; the shown drive's
    // own) holds that drive's files, not the shown folder's: the deeper
    // folder decides (#2119: drive C: in the installer's folder, every
    // file an installer made in C:\TEMP refused as D:'s).
    let roots: Vec<PathBuf> = (b'C'..=b'Z').filter_map(root_of).filter_map(|root| root.canonicalize().ok()).collect();
    drives.iter().any(|(_, _, shown)| {
        let Ok(shown) = shown.canonicalize() else { return false };
        real.starts_with(&shown) && !roots.iter().any(|root| root.starts_with(&shown) && real.starts_with(root))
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
    pub(super) static REPLACING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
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
pub(super) fn own_on_shown_drive(host: &std::path::Path, write: bool) {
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
pub(super) fn copy_with_time(from: &std::path::Path, to: &std::path::Path) -> ::std::io::Result<()> {
    ::std::fs::copy(from, to)?;
    if let Ok(modified) = ::std::fs::metadata(from).and_then(|m| m.modified()) {
        // (A read-only file's copy is read-only: set through the path.)
        let _ = ::std::fs::File::open(to).and_then(|file| file.set_modified(modified));
    }
    Ok(())
}

/// Move `from` to `to` (host files), as `std::fs::rename` does, carrying
/// what is kept for `from` (#536) with `to`'s entries settled before the
/// rename and `from`'s forgotten after (#3067). What leaves a drive that
/// only shows a host folder is copied out whole and then removed from the
/// drive: a link moved to another drive would stay a link there, and a
/// later write through it would change the file shown (#894).
pub fn move_host(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    let covered = super::cover_move(from, to);
    let result = move_host_inner(from, to);
    if let Some(covered) = covered {
        match &result {
            Ok(()) => covered.finish(),
            Err(_) => covered.cancel(std::fs::symlink_metadata(to).is_ok()),
        }
    }
    result
}

fn move_host_inner(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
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
