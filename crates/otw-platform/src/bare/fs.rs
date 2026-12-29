//! Files, through the system (`System`): read a part at a time as they are
//! read, shared by every handle open on them (`open_files`), what handles
//! write kept in pages (`file_pages`) and written back when flushed or
//! when a handle that changed them is dropped.

use alloc::string::String;
use alloc::vec::Vec;

use super::io::{self, Error, ErrorKind, Read, Seek, SeekFrom, Write};
use super::path::{Path, PathBuf};
use super::system;
use super::time::SystemTime;

fn not_found() -> Error {
    Error::from(ErrorKind::NotFound)
}

fn failed() -> Error {
    Error::from(ErrorKind::Other)
}

fn text(path: &impl AsRef<Path>) -> &str {
    path.as_ref().as_str()
}

pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    // Open now: as its handles have made it.
    if let Some(shared) = OPEN.get_file(text(&path), identity(text(&path))) {
        let open = lock(&shared);
        return open.read_all(&Drives).ok_or_else(|| short_of_memory(open.len()).unwrap_or_else(failed));
    }
    system().read_file(text(&path)).ok_or_else(|| system().info(text(&path)).and_then(|info| short_of_memory(info.size)).unwrap_or_else(not_found))
}

/// The error of a file `size` bytes long that could not be read whole, if
/// that is because there is no memory for it (#2853).
fn short_of_memory(size: u64) -> Option<Error> {
    let fits = usize::try_from(size).is_ok_and(crate::sized::has_room);
    (!fits).then(|| Error::from(ErrorKind::OutOfMemory))
}

pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    String::from_utf8(read(path)?).map_err(|_| Error::from(ErrorKind::InvalidData))
}

pub fn write(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> io::Result<()> {
    let _told = super::fs_told::Told::write(text(&path));
    // Open now: through its handles' contents, which would otherwise
    // read the drive's new bytes as theirs.
    if let Some(shared) = OPEN.get_file(text(&path), identity(text(&path))) {
        let mut open = lock(&shared);
        open.set_len(0);
        open.write_at(&Drives, 0, contents.as_ref(), false).ok_or_else(failed)?;
        return flush_contents(&mut open);
    }
    OPEN.writing(&[text(&path)], || system().write_file(text(&path), contents.as_ref())).then_some(()).ok_or_else(failed)
}

pub fn create_dir(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    let _told = super::fs_told::Told::create_dir(path.as_str());
    // The errors programs tell apart (Windows: ERROR_ALREADY_EXISTS,
    // ERROR_PATH_NOT_FOUND).
    if system().info(path.as_str()).is_some() {
        return Err(Error::from(ErrorKind::AlreadyExists));
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_str().is_empty()) {
        if !parent.is_dir() {
            return Err(not_found());
        }
    }
    system().create_dir(path.as_str()).then_some(()).ok_or_else(failed)
}

pub fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    if path.as_str().is_empty() || path.is_dir() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        create_dir_all(parent)?;
    }
    create_dir(path)
}

/// The files open now, shared by their handles.
static OPEN: super::super::open_files::OpenFiles = super::super::open_files::OpenFiles::new();

fn lock(shared: &super::super::open_files::Shared) -> super::sync::MutexGuard<'_, super::super::open_files::Contents> {
    shared.lock().unwrap_or_else(super::sync::PoisonError::into_inner)
}

/// Where open files' bytes are: the system's drives.
struct Drives;

impl super::super::open_files::Store for Drives {
    fn read_at(&self, path: &str, offset: u64, buffer: &mut [u8]) -> Option<usize> {
        system().read_file_at(path, offset, buffer)
    }
    fn write_whole(&self, path: &str, data: &[u8]) -> bool {
        system().write_back_file(path, data)
    }
    fn write_parts(&self, path: &str, size: u64, parts: &[(u64, &[u8])]) -> bool {
        system().write_file_parts(path, size, parts)
    }
    fn can_hold(&self, path: &str, on_drive: u64, size: u64) -> bool {
        system().can_hold(path, on_drive, size)
    }
    fn sync(&self, path: &str) -> bool {
        system().sync_drive(path)
    }
    fn promise(&self, path: &str, from: u64, to: u64) -> Option<u64> {
        system().promise(path, from, to)
    }
    fn unpromise(&self, path: &str, from: u64, to: u64) {
        system().unpromise(path, from, to)
    }
}

/// The file at `path` is about to go from its drive (deleted, or
/// replaced by a rename) with no other name left: its handles keep what
/// it held, read into memory first. If it cannot be held there, the file
/// stays: a program runs from its open file (#2853).
fn detach(path: &str, linked: Option<(u64, u64)>) -> io::Result<()> {
    match OPEN.get(path).filter(|_| linked.is_none()) {
        Some(shared) if !lock(&shared).detach(&Drives) => Err(Error::from(ErrorKind::OutOfMemory)),
        _ => Ok(()),
    }
}

/// The file open by the name `path` if it has other names (hard links) on
/// its drive: told before `path` goes, so that it can be found a name it
/// still has after (`remaining`).
fn linked(path: &str) -> Option<(u64, u64)> {
    let file = OPEN.get(path)?.lock().unwrap_or_else(super::sync::PoisonError::into_inner).file?;
    system().info(path).filter(|info| info.links > 1 && info.file == Some(file)).map(|_| file)
}

/// A name the file `linked` still has on its drive, the name it was open
/// by gone (#1240).
fn remaining(linked: Option<(u64, u64)>) -> Option<String> {
    system().name_of(linked?)
}

pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    let path = text(&path);
    let _told = super::fs_told::Told::remove(path);
    let linked = linked(path);
    detach(path, linked)?;
    if !OPEN.writing(&[path], || system().remove(path)) {
        return Err(not_found());
    }
    OPEN.remove(path, remaining(linked).as_deref());
    Ok(())
}

pub fn remove_dir(path: impl AsRef<Path>) -> io::Result<()> {
    remove_file(path)
}

pub fn remove_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    if let Some(entries) = system().list(path.as_str()) {
        for entry in entries {
            let child = path.join(&entry.name);
            if entry.directory {
                remove_dir_all(&child)?;
            } else {
                remove_file(&child)?;
            }
        }
    }
    remove_file(path)
}

pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    // What open handles wrote goes along (written back first, so the
    // file renamed has it), open by this name or another of the file's.
    let (from, to) = (text(&from), text(&to));
    let _told = super::fs_told::Told::rename(from, to);
    let moving = OPEN.get_file(from, identity(from));
    if let Some(shared) = &moving {
        flush_contents(&mut lock(shared))?;
    }
    // A file replaced that has other names lives on through them; one
    // that has none, its handles keep reading (not the file renamed, by
    // another spelling or name).
    let linked = linked(to);
    if !OPEN.get(to).is_some_and(|there| moving.as_ref().is_some_and(|moving| super::sync::Arc::ptr_eq(moving, &there))) {
        detach(to, linked)?;
    }
    if !OPEN.writing(&[from, to], || system().rename(from, to)) {
        return Err(failed());
    }
    OPEN.rename(from, to, remaining(linked).as_deref());
    Ok(())
}

/// `link` becomes another name of the file at `original` (`std`'s): what
/// open handles wrote is written back first, so that the file has it
/// by both names.
pub fn hard_link(original: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    let (from, to) = (text(&original), text(&link));
    let _told = super::fs_told::Told::link(to);
    if let Some(shared) = OPEN.get_file(from, identity(from)) {
        flush_contents(&mut shared.lock().unwrap_or_else(super::sync::PoisonError::into_inner))?;
    }
    OPEN.writing(&[to], || system().hard_link(from, to)).map_err(Error::from)
}

pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<u64> {
    // (Open by this name or another of the file's: as its handles have
    // made it, `read`.)
    let data = read(from)?;
    write(to, &data)?;
    Ok(data.len() as u64)
}

#[derive(Clone, Debug)]
pub struct Metadata {
    info: super::FileInfo,
    /// An open file's path: its times are looked up on its drive when
    /// asked for (not on every size asked), and whether its handles wrote
    /// to it since it was written back (then it was modified now).
    times_of: Option<(String, bool)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileType {
    directory: bool,
}

impl FileType {
    pub fn is_dir(&self) -> bool {
        self.directory
    }
    pub fn is_file(&self) -> bool {
        !self.directory
    }
    pub fn is_symlink(&self) -> bool {
        false
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Permissions {
    readonly: bool,
}

impl Permissions {
    pub fn readonly(&self) -> bool {
        self.readonly
    }
    pub fn set_readonly(&mut self, readonly: bool) {
        self.readonly = readonly;
    }
}

impl Metadata {
    pub fn len(&self) -> u64 {
        self.info.size
    }
    pub fn is_dir(&self) -> bool {
        self.info.directory
    }
    pub fn is_file(&self) -> bool {
        !self.info.directory
    }
    pub fn file_type(&self) -> FileType {
        FileType { directory: self.info.directory }
    }
    /// Written, made, last opened (FILETIMEs, to what the drive keeps);
    /// one the drive does not say: the write time.
    fn times(&self) -> (u64, u64, u64) {
        let (mut written, created, accessed) = match &self.times_of {
            Some((path, _)) => system().info(path).map_or((self.info.written, 0, 0), |i| (i.written, i.created, i.accessed)),
            None => (self.info.written, self.info.created, self.info.accessed),
        };
        if self.times_of.as_ref().is_some_and(|(_, dirty)| *dirty) {
            written = crate::filetime::from_unix_us(system().unix_time_us());
        }
        (written, crate::filetime::or(created, written), crate::filetime::or(accessed, written))
    }
    pub fn modified(&self) -> io::Result<SystemTime> {
        Ok(SystemTime::from_filetime(self.times().0))
    }
    pub fn created(&self) -> io::Result<SystemTime> {
        Ok(SystemTime::from_filetime(self.times().1))
    }
    pub fn accessed(&self) -> io::Result<SystemTime> {
        Ok(SystemTime::from_filetime(self.times().2))
    }
    /// Read-only: the drive's FILE_ATTRIBUTE_READONLY (a file's: a
    /// directory's says nothing about writing in it).
    pub fn permissions(&self) -> Permissions {
        Permissions { readonly: !self.info.directory && self.attributes() & 1 != 0 }
    }
    /// The FILE_ATTRIBUTE_* flags the drive keeps (not `std`'s): read-only,
    /// hidden, system, archive (0: none). An open file's are looked up on
    /// its drive when asked for, as its times are.
    pub fn attributes(&self) -> u32 {
        match &self.times_of {
            Some((path, _)) => system().info(path).map_or(0, |i| i.attributes),
            None => self.info.attributes,
        }
    }
    /// The file itself on its drive, whatever name reached it (not
    /// `std`'s): its volume and number there (NTFS: the MFT record); None
    /// where its drive does not tell files apart (FAT).
    pub fn file(&self) -> Option<(u64, u64)> {
        self.info.file
    }
    /// How many names (hard links) the file has (not `std`'s). An open
    /// file's are looked up on its drive when asked for.
    pub fn links(&self) -> u32 {
        let links = match &self.times_of {
            Some((path, _)) if self.info.file.is_some() => system().info(path).map_or(1, |i| i.links),
            _ => self.info.links,
        };
        links.max(1)
    }
}

/// The file at `path` itself (`Metadata::file`), without looking it up on
/// a drive that does not tell files apart (not `std`'s).
pub fn identity(path: impl AsRef<Path>) -> Option<(u64, u64)> {
    let path = text(&path);
    if !system().tells_files_apart(path) {
        return None;
    }
    if let Some(file) = OPEN.get(path).and_then(|shared| shared.lock().unwrap_or_else(super::sync::PoisonError::into_inner).file) {
        return Some(file);
    }
    system().info(path)?.file
}

pub fn metadata(path: impl AsRef<Path>) -> io::Result<Metadata> {
    let mut info = system().info(text(&path)).ok_or_else(not_found)?;
    // A file open now (by this name or another of its) is as long as its
    // handles have made it.
    if let Some(shared) = OPEN.get_file(text(&path), info.file) {
        info.size = lock(&shared).len();
    }
    Ok(Metadata { info, times_of: None })
}

/// `components` below `directory` as the drive spells them, in one walk
/// (not `std`'s): those not there are kept as given.
pub fn spelled(directory: impl AsRef<Path>, components: &[&str]) -> Vec<String> {
    let mut names = system().spell(text(&directory), components);
    names.extend(components[names.len()..].iter().map(|c| String::from(*c)));
    names
}

pub fn symlink_metadata(path: impl AsRef<Path>) -> io::Result<Metadata> {
    metadata(path)
}

/// Read-only on or off: the drive's FILE_ATTRIBUTE_READONLY, its other
/// attributes kept.
pub fn set_permissions(path: impl AsRef<Path>, permissions: Permissions) -> io::Result<()> {
    let attributes = metadata(&path)?.attributes();
    set_attributes(path, (attributes & !1) | u32::from(permissions.readonly))
}

/// Set the FILE_ATTRIBUTE_* flags the drive keeps (read-only, hidden,
/// system, archive) of the file or directory at `path` (not `std`'s).
pub fn set_attributes(path: impl AsRef<Path>, attributes: u32) -> io::Result<()> {
    let _told = super::fs_told::Told::attributes(text(&path));
    if system().set_attributes(text(&path), attributes) {
        Ok(())
    } else if system().info(text(&path)).is_none() {
        Err(not_found())
    } else {
        Err(Error::from(ErrorKind::Unsupported))
    }
}

pub struct DirEntry {
    directory: PathBuf,
    info: super::FileInfo,
}

impl DirEntry {
    pub fn path(&self) -> PathBuf {
        self.directory.join(&self.info.name)
    }
    pub fn file_name(&self) -> super::path::OsString {
        self.info.name.clone().into()
    }
    pub fn metadata(&self) -> io::Result<Metadata> {
        Ok(Metadata { info: self.info.clone(), times_of: None })
    }
    pub fn file_type(&self) -> io::Result<FileType> {
        Ok(FileType { directory: self.info.directory })
    }
    /// The entry's 8.3 name, when FAT keeps one beside its long name.
    pub fn short_name(&self) -> &str {
        &self.info.short_name
    }
}

pub struct ReadDir(alloc::vec::IntoIter<DirEntry>);

impl Iterator for ReadDir {
    type Item = io::Result<DirEntry>;
    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(Ok)
    }
}

pub fn read_dir(path: impl AsRef<Path>) -> io::Result<ReadDir> {
    let directory = path.as_ref().to_path_buf();
    let entries = system().list(directory.as_str()).ok_or_else(not_found)?;
    Ok(ReadDir(
        entries
            .into_iter()
            .map(|info| DirEntry { directory: directory.clone(), info })
            .collect::<Vec<_>>()
            .into_iter(),
    ))
}

/// Times to set on a file (`File::set_times`); one not set is left.
#[derive(Clone, Copy, Debug, Default)]
pub struct FileTimes {
    accessed: Option<SystemTime>,
    modified: Option<SystemTime>,
    created: Option<SystemTime>,
}

impl FileTimes {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn set_accessed(mut self, time: SystemTime) -> Self {
        self.accessed = Some(time);
        self
    }
    pub fn set_modified(mut self, time: SystemTime) -> Self {
        self.modified = Some(time);
        self
    }
    /// (std has it on Windows and macOS, as an extension.)
    pub fn set_created(mut self, time: SystemTime) -> Self {
        self.created = Some(time);
        self
    }
}

/// An open file: its contents in memory, shared with the file's other
/// handles, and this handle's position.
pub struct File(super::sync::Mutex<OpenFile>);

struct OpenFile {
    path: PathBuf,
    contents: super::super::open_files::Shared,
    position: u64,
    writable: bool,
    /// Opened to read (`OpenOptions::read`, #1402).
    readable: bool,
    /// Every write at the end of the file (`OpenOptions::append`, #580).
    append: bool,
    /// A directory, opened to ask about it (no data).
    directory: bool,
}

fn flush_contents(contents: &mut super::super::open_files::Contents) -> io::Result<()> {
    // (A folder watching this file hears of the write-back, #1831.)
    let _told = (contents.dirty && !contents.deleted).then(|| super::fs_told::Told::write(&contents.path));
    OPEN.flush(contents, &Drives).then_some(()).ok_or_else(failed)
}

impl core::fmt::Debug for File {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("File").field(&self.0.lock().unwrap_or_else(super::sync::PoisonError::into_inner).path).finish()
    }
}

impl OpenFile {
    fn contents(&self) -> super::sync::MutexGuard<'_, super::super::open_files::Contents> {
        self.contents.lock().unwrap_or_else(super::sync::PoisonError::into_inner)
    }
    fn flush(&mut self) -> io::Result<()> {
        flush_contents(&mut self.contents())
    }
}

impl File {
    pub fn open(path: impl AsRef<Path>) -> io::Result<File> {
        OpenOptions::new().read(true).open(path)
    }
    pub fn create(path: impl AsRef<Path>) -> io::Result<File> {
        OpenOptions::new().write(true).create(true).truncate(true).open(path)
    }
    pub fn options() -> OpenOptions {
        OpenOptions::new()
    }
    /// As long as its handles have made it; its times the drive's
    /// (looked up when asked for), modified now if written to and not
    /// yet written back.
    pub fn metadata(&self) -> io::Result<Metadata> {
        let file = self.0.lock().unwrap_or_else(super::sync::PoisonError::into_inner);
        let (size, dirty, identity) = {
            let contents = file.contents();
            (contents.len(), contents.dirty, contents.file)
        };
        Ok(Metadata {
            info: super::FileInfo {
                name: file.path.file_name().map(|n| n.to_string_lossy().into()).unwrap_or_default(),
                directory: file.directory,
                size,
                written: crate::filetime::from_unix_us(system().unix_time_us()),
                file: identity,
                links: 1,
                ..super::FileInfo::default()
            },
            times_of: Some((file.path.as_str().into(), dirty)),
        })
    }
    /// Set the file's times on its drive (`FileTimes`): what its handles
    /// wrote is written back first, so a later write-back does not stamp
    /// it again.
    pub fn set_times(&self, times: FileTimes) -> io::Result<()> {
        let mut file = self.0.lock().unwrap_or_else(super::sync::PoisonError::into_inner);
        file.flush()?;
        let filetime = |time: Option<SystemTime>| time.map(|t| t.filetime());
        let _told = super::fs_told::Told::times(file.path.as_str(), times.created.is_some(), times.accessed.is_some(), times.modified.is_some());
        system()
            .set_times(file.path.as_str(), filetime(times.created), filetime(times.accessed), filetime(times.modified))
            .map_err(Error::from)
    }
    pub fn set_modified(&self, time: SystemTime) -> io::Result<()> {
        self.set_times(FileTimes::new().set_modified(time))
    }
    pub fn set_len(&self, size: u64) -> io::Result<()> {
        let file = self.0.lock().unwrap_or_else(super::sync::PoisonError::into_inner);
        // A handle opened for reading only cannot change the size (as the
        // host's ftruncate refuses one; `_chsize`, #1190).
        if !file.writable {
            return Err(Error::from(ErrorKind::PermissionDenied));
        }
        // (A program's size takes no memory: the pages it changes do.)
        // One its drive has no room for is refused now, the file left as
        // it was (#1828).
        let mut contents = file.contents();
        if !contents.resize(&Drives, size) {
            return Err(Error::from(ErrorKind::StorageFull));
        }
        contents.changed(system().now_us());
        Ok(())
    }
    /// Whether the file could be made `size` bytes long, its drive having
    /// room (not `std`'s; an allocation size asked for, #1828).
    pub fn can_hold(&self, size: u64) -> bool {
        self.0.lock().unwrap_or_else(super::sync::PoisonError::into_inner).contents().can_hold(&Drives, size)
    }
    /// FlushFileBuffers (#1833): what the file's handles changed written
    /// back, then its drive's cache flushed, before it returns
    /// (`OpenFiles::sync`). The handle's own lock is not kept meanwhile:
    /// this moves nothing of the handle's.
    pub fn sync_all(&self) -> io::Result<()> {
        let contents = self.0.lock().unwrap_or_else(super::sync::PoisonError::into_inner).contents.clone();
        OPEN.sync(&contents, &Drives).then_some(()).ok_or_else(failed)
    }
    pub fn sync_data(&self) -> io::Result<()> {
        self.sync_all()
    }
    /// Whether every write goes to the end of the file (opened with
    /// `OpenOptions::append`), wherever the position is.
    pub fn appends(&self) -> bool {
        self.0.lock().unwrap_or_else(super::sync::PoisonError::into_inner).append
    }
    /// Whether it was opened to write (`OpenOptions::write` or `append`).
    pub fn writable(&self) -> bool {
        self.0.lock().unwrap_or_else(super::sync::PoisonError::into_inner).writable
    }
    /// Whether it was opened to read (`OpenOptions::read`; one opened to
    /// write only cannot).
    pub fn readable(&self) -> bool {
        self.0.lock().unwrap_or_else(super::sync::PoisonError::into_inner).readable
    }
    pub fn try_clone(&self) -> io::Result<File> {
        let file = self.0.lock().unwrap_or_else(super::sync::PoisonError::into_inner);
        Ok(File(super::sync::Mutex::new(OpenFile {
            path: file.path.clone(),
            contents: file.contents.clone(),
            position: file.position,
            writable: file.writable,
            readable: file.readable,
            append: file.append,
            directory: file.directory,
        })))
    }
    pub fn set_permissions(&self, _: Permissions) -> io::Result<()> {
        Ok(())
    }
    /// Up to `length` bytes from `at` (the position moved there first)
    /// or from the position, the position moved past them (not `std`'s):
    /// one step under the handle's lock, so that another thread's read,
    /// write or seek of the handle comes before or after it, never in
    /// between, as Windows' file object lock has a synchronous handle's
    /// I/O (#1825: a caller reads without its process's lock). No more
    /// than the file has left is made room for.
    pub fn read_from(&self, at: Option<u64>, length: usize) -> io::Result<Vec<u8>> {
        let mut file = self.0.lock().unwrap_or_else(super::sync::PoisonError::into_inner);
        if let Some(at) = at {
            file.position = at;
        }
        let position = file.position;
        let read = {
            let contents = file.contents();
            let left = contents.len().saturating_sub(position);
            let mut buffer = alloc::vec![0u8; (length as u64).min(left) as usize];
            let n = contents.read_at(&Drives, position, &mut buffer).ok_or_else(failed)?;
            buffer.truncate(n);
            buffer
        };
        file.position += read.len() as u64;
        Ok(read)
    }
    /// Write `bytes` at `at` (the position moved there first), at the
    /// position, or at the end for a handle that appends, the position
    /// moved past them (not `std`'s): one step, as [`File::read_from`].
    pub fn write_from(&self, at: Option<u64>, bytes: &[u8]) -> io::Result<usize> {
        let mut file = self.0.lock().unwrap_or_else(super::sync::PoisonError::into_inner);
        if !file.writable {
            return Err(Error::from(ErrorKind::PermissionDenied));
        }
        if let Some(at) = at {
            file.position = at;
        }
        let (position, append) = (file.position, file.append);
        let end = write_contents(&mut file.contents(), position, bytes, append)?;
        file.position = end;
        Ok(bytes.len())
    }
}

/// A handle's write into the file's contents: where it ends. Its first
/// change not written back starts the time it may be held (#1826). One
/// that makes the file longer than its drive has room for is refused,
/// nothing written: `StorageFull` (WriteFile's ERROR_DISK_FULL, #1834).
fn write_contents(contents: &mut super::super::open_files::Contents, position: u64, bytes: &[u8], append: bool) -> io::Result<u64> {
    let end = contents.write(&Drives, position, bytes, append).map_err(|refused| match refused {
        crate::file_pages::Refused::Full => Error::from(ErrorKind::StorageFull),
        crate::file_pages::Refused::Unreadable => Error::from(ErrorKind::OutOfMemory),
    })?;
    contents.changed(system().now_us());
    Ok(end)
}

/// The paths (in lower case, `/d/folder/file`) of the files open now, in
/// programs and in OTW itself: what keeps a drive from being closed
/// (#2275).
pub fn open_paths() -> Vec<String> {
    OPEN.paths()
}

/// Write back what open files' handles changed (#1826): the files whose
/// first change not yet written back was made
/// `file_pages::WRITE_BACK_AFTER_US` or more ago, or, `all` (the machine
/// stopping), every file with changes, waiting for one a handle is
/// busy with. How many were written back. The kernel's lazy writer task
/// asks four times a second, as Windows' lazy writer writes what was
/// changed within seconds; a file whose write-back fails is tried again
/// that long after.
pub fn write_back_held(all: bool) -> usize {
    let after = (!all).then_some(crate::file_pages::WRITE_BACK_AFTER_US);
    let now = system().now_us();
    let mut written = 0;
    for shared in OPEN.due(now, after) {
        let contents = if all {
            lock(&shared)
        } else {
            // (Busy since it was found: the next time.)
            match shared.try_lock() {
                Ok(contents) => contents,
                Err(_) => continue,
            }
        };
        if !contents.due(now, after) {
            continue;
        }
        // A step at a time, the file let go between two (#1837): the
        // program's own reads and writes of it get in.
        if OPEN.write_back(&shared, &Drives, crate::file_pages::SLICE, Some(contents), &mut || system().yield_now()) {
            written += 1;
        } else {
            lock(&shared).since = Some(now);
        }
    }
    written
}

impl Read for &File {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut file = self.0.lock().unwrap_or_else(super::sync::PoisonError::into_inner);
        let position = file.position;
        let n = file.contents().read_at(&Drives, position, buffer).ok_or_else(failed)?;
        file.position += n as u64;
        Ok(n)
    }
}

impl Write for &File {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let mut file = self.0.lock().unwrap_or_else(super::sync::PoisonError::into_inner);
        if !file.writable {
            return Err(Error::from(ErrorKind::PermissionDenied));
        }
        let (position, append) = (file.position, file.append);
        let end = write_contents(&mut file.contents(), position, buffer, append)?;
        file.position = end;
        Ok(buffer.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.lock().unwrap_or_else(super::sync::PoisonError::into_inner).flush()
    }
}

impl Seek for &File {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let mut file = self.0.lock().unwrap_or_else(super::sync::PoisonError::into_inner);
        let position = match from {
            SeekFrom::Start(offset) => offset as i64,
            SeekFrom::End(offset) => file.contents().len() as i64 + offset,
            SeekFrom::Current(offset) => file.position as i64 + offset,
        };
        if position < 0 {
            return Err(Error::from(ErrorKind::InvalidInput));
        }
        file.position = position as u64;
        Ok(file.position)
    }
}

impl Read for File {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        (&*self).read(buffer)
    }
}

impl Write for File {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        (&*self).write(buffer)
    }
    fn flush(&mut self) -> io::Result<()> {
        (&*self).flush()
    }
}

impl Seek for File {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        (&*self).seek(from)
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = self.0.lock().unwrap_or_else(super::sync::PoisonError::into_inner).flush();
    }
}

#[derive(Clone, Debug, Default)]
pub struct OpenOptions {
    read: bool,
    write: bool,
    append: bool,
    truncate: bool,
    create: bool,
    create_new: bool,
}

impl OpenOptions {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn read(&mut self, on: bool) -> &mut Self {
        self.read = on;
        self
    }
    pub fn write(&mut self, on: bool) -> &mut Self {
        self.write = on;
        self
    }
    pub fn append(&mut self, on: bool) -> &mut Self {
        self.append = on;
        self
    }
    pub fn truncate(&mut self, on: bool) -> &mut Self {
        self.truncate = on;
        self
    }
    pub fn create(&mut self, on: bool) -> &mut Self {
        self.create = on;
        self
    }
    pub fn create_new(&mut self, on: bool) -> &mut Self {
        self.create_new = on;
        self
    }
    pub fn open(&self, path: impl AsRef<Path>) -> io::Result<File> {
        let path = path.as_ref().to_path_buf();
        let writable = self.write || self.append;
        // A directory opens (to ask about it, as Windows programs do), but
        // has nothing to read or write.
        let info = if OPEN.get(path.as_str()).is_none() { system().info(path.as_str()) } else { None };
        if info.as_ref().is_some_and(|i| i.directory) {
            if self.create_new {
                return Err(Error::from(ErrorKind::AlreadyExists));
            }
            let contents = super::sync::Arc::new(super::sync::Mutex::new(super::super::open_files::Contents::default()));
            return Ok(File(super::sync::Mutex::new(OpenFile { path, contents, position: 0, writable: false, readable: false, append: false, directory: true })));
        }
        let mut found = true;
        // Another name of the file (a hard link) open now: its copy.
        let identity = info.and_then(|i| i.file);
        let contents = OPEN
            .open(path.as_str(), identity, || {
                // (Its size only: its bytes are read when asked for.)
                found = true;
                system().info(path.as_str()).filter(|info| !info.directory).map(|info| info.size).or_else(|| {
                    found = false;
                    (self.create || self.create_new).then_some(0)
                })
            })
            .ok_or_else(not_found)?;
        let mut file = OpenFile { path, contents, position: 0, writable, readable: self.read, append: self.append, directory: false };
        {
            let mut contents = file.contents();
            if self.create_new && found {
                return Err(Error::from(ErrorKind::AlreadyExists));
            }
            if !found || (self.truncate && writable) {
                if found {
                    contents.set_len(0);
                }
                contents.dirty = writable;
            }
            if self.append {
                let end = contents.len();
                drop(contents);
                file.position = end;
            }
        }
        file.flush()?;
        Ok(File(super::sync::Mutex::new(file)))
    }
}
