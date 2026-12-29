//! The files of loaded images (#2451): a running program's exe, a loaded
//! DLL, a file loaded with LoadLibraryEx as an image resource or a data
//! file. Installers and updaters find out by them that a file is in use,
//! and then rename it or leave it to MoveFileEx's
//! MOVEFILE_DELAY_UNTIL_REBOOT.
//!
//! As measured on Windows Server 2025 and 2022, 32- and 64-bit
//! (`scripts/windows-oracle/image2451.c`, `testdata/image2451-windows.txt`),
//! while an image of the file is loaded in any process:
//!
//! - An open that writes its data (FILE_WRITE_DATA, whatever the share
//!   mode), or empties it (CREATE_ALWAYS, TRUNCATE_EXISTING), is
//!   ERROR_SHARING_VIOLATION, by any of its names. Reading, appending
//!   only, its attributes, DELETE access and its streams are let through.
//! - Deleting it (DeleteFile, FILE_FLAG_DELETE_ON_CLOSE, a disposition)
//!   and putting another file in its place (MoveFileEx, a rename through a
//!   handle) is ERROR_ACCESS_DENIED; copying over it
//!   ERROR_SHARING_VIOLATION. One of several names (hard links) of it is
//!   deleted by DeleteFile and replaced.
//! - It is renamed and moved, and stays refused by the new name; a file
//!   made by the old one is free. ReplaceFile, which renames, works.
//! - It ends with the last loader: FreeLibrary's last, or the process,
//!   however it ends.
//!
//! A view of the file's bytes (LOAD_LIBRARY_AS_DATAFILE) refuses less:
//! emptying it or copying over it (ERROR_USER_MAPPED_FILE), and a
//! disposition without POSIX semantics (ERROR_ACCESS_DENIED).
//!
//! All of it is in this table alone, under the file itself (its [`key`]):
//! a hard link, another drive letter or a redirected `System32` path is
//! the same file, and nothing on the disk says a file is loaded.

use super::*;

/// ERROR_USER_MAPPED_FILE.
pub const ERROR_USER_MAPPED_FILE: u32 = 1224;

/// Who has a file loaded: a process, and what of it (the module's base, a
/// data file's handle, [`PROGRAM`] for the program's own file).
pub type Loader = (u32, u32);

/// The [`Loader`]'s second half for the file a process runs.
pub const PROGRAM: u32 = 0;

/// How a file is loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Laid out as an image: the program, a DLL, an image resource.
    Image,
    /// A view of the file's bytes.
    Data,
}

/// A file some process has loaded.
#[derive(Clone, Debug)]
pub(super) struct Held {
    loader: Loader,
    kind: Kind,
    /// The file ([`key`]).
    key: String,
    /// The name it was loaded by ([`File::name`]) and its host path, both
    /// moved with a rename. None once that name went with another hard
    /// link left.
    at: Option<(String, String)>,
}

impl Held {
    /// Whether `key` still tells this file: one that went behind the
    /// table's back (OTW's own code replaced it) has left its number for
    /// another file to have.
    fn is(&self, key: &str) -> bool {
        self.key == key && self.at.as_ref().is_none_or(|(_, path)| super::key(path) == key)
    }
}

/// How a file is to be deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removal {
    /// FILE_FLAG_DELETE_ON_CLOSE.
    OnClose,
    /// FileDispositionInfo.
    Disposition,
    /// FileDispositionInfoEx with these flags.
    DispositionEx(u32),
}

/// FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.
const POSIX: u32 = 2;
/// FILE_DISPOSITION_FLAG_FORCE_IMAGE_SECTION_CHECK.
const IMAGE_CHECK: u32 = 4;

impl Removal {
    /// DeleteFile's: the POSIX way.
    pub const DELETE_FILE: Self = Self::DispositionEx(1 | POSIX);
}

/// Whether the file at `path` has no other name (hard link).
fn only_name(path: &str) -> bool {
    !std::fs::metadata(path).is_ok_and(|metadata| links(&metadata) > 1)
}

/// Whether an open with `access` may change the file's data in place
/// (FILE_WRITE_DATA): an appending one alone does not count.
pub fn writes_data(access: u32) -> bool {
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const GENERIC_ALL: u32 = 0x1000_0000;
    const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
    const FILE_WRITE_DATA: u32 = 2;
    access & (GENERIC_WRITE | GENERIC_ALL | MAXIMUM_ALLOWED | FILE_WRITE_DATA) != 0
}

impl Shares {
    /// `loader` has the file at host path `path` loaded (in the place of
    /// what it had). Nothing for a path that is no file.
    pub fn hold(&mut self, path: &str, loader: Loader, kind: Kind) {
        self.let_go(loader);
        if !std::path::Path::new(path).is_file() {
            return;
        }
        let file = File::of(path);
        self.loaded.push(Held { loader, kind, key: file.key, at: Some((file.name, path.to_owned())) });
    }

    /// `loader` let go of its file.
    pub fn let_go(&mut self, loader: Loader) {
        self.loaded.retain(|held| held.loader != loader);
    }

    /// Process `pid` let go of every file it had loaded.
    pub fn let_go_all(&mut self, pid: u32) {
        self.loaded.retain(|held| held.loader.0 != pid);
    }

    /// The processes that have the file `key` loaded as an image.
    pub(super) fn image_loaders<'a>(&'a self, key: &'a str) -> impl Iterator<Item = u32> + 'a {
        self.loaded.iter().filter(move |held| held.kind == Kind::Image && held.is(key)).map(|held| held.loader.0)
    }

    /// How the file at `path` is loaded, by anyone: as an image, if both
    /// ways.
    pub fn loaded_as(&self, path: &str) -> Option<Kind> {
        // (The file is not asked about while nothing is loaded.)
        if self.loaded.is_empty() {
            return None;
        }
        let key = key(path);
        let mut held = self.loaded.iter().filter(|held| held.is(&key)).map(|held| held.kind).peekable();
        held.peek()?;
        Some(if held.any(|kind| kind == Kind::Image) { Kind::Image } else { Kind::Data })
    }

    /// Whether the file at `path` may be loaded: not while a handle on it
    /// writes, or does not share reading (ERROR_SHARING_VIOLATION).
    pub fn may_load(&self, path: &str) -> Result<(), u32> {
        self.check(path, FILE_SHARE_READ, FILE_SHARE_READ | FILE_SHARE_DELETE)
    }

    /// Whether the file at `path` may be opened to have its data written
    /// (`writes`: [`writes_data`]) or emptied, as what has it loaded goes.
    pub fn may_write(&self, path: &str, writes: bool, empties: bool) -> Result<(), u32> {
        if !writes && !empties {
            return Ok(());
        }
        match self.loaded_as(path) {
            Some(Kind::Image) => Err(ERROR_SHARING_VIOLATION),
            Some(Kind::Data) if empties => Err(ERROR_USER_MAPPED_FILE),
            _ => Ok(()),
        }
    }

    /// Whether another file may be copied over the loaded one at `path`.
    pub fn may_copy_over(&self, path: &str) -> Result<(), u32> {
        match self.loaded_as(path) {
            Some(_) => {
                self.check(path, FILE_SHARE_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)?;
                self.may_write(path, true, true)
            }
            None => Ok(()),
        }
    }

    /// Whether the file at `path` may be deleted, as what has it loaded
    /// goes ([`may_delete`](Self::may_delete): as its handles go). One of
    /// several names of it may by FileDispositionInfoEx, and so by
    /// DeleteFile.
    pub fn may_remove(&self, path: &str, how: Removal) -> Result<(), u32> {
        let Some(kind) = self.loaded_as(path) else { return Ok(()) };
        let refused = match (kind, how) {
            (kind, Removal::OnClose) => kind == Kind::Image,
            (_, Removal::Disposition) => true,
            (_, Removal::DispositionEx(flags)) if flags & IMAGE_CHECK != 0 => true,
            (Kind::Data, Removal::DispositionEx(flags)) if flags & POSIX != 0 => false,
            (_, Removal::DispositionEx(_)) => only_name(path),
        };
        if refused {
            return Err(ERROR_ACCESS_DENIED);
        }
        Ok(())
    }

    /// Whether DeleteFile may delete the file at `path`.
    pub fn may_delete_file(&self, path: &str) -> Result<(), u32> {
        self.may_delete(path, None)?;
        self.may_remove(path, Removal::DELETE_FILE)
    }

    /// Whether `owner`'s handle may have its file's deletion made pending,
    /// as what has the file loaded goes.
    pub fn may_dispose(&self, owner: Owner, how: Removal) -> Result<(), u32> {
        match self.host_path_of(owner) {
            Some(path) => self.may_remove(&path, how),
            None => Ok(()),
        }
    }

    /// Whether another file may take the place of the one at `path`: not
    /// of a loaded image (ERROR_ACCESS_DENIED), but for one of several
    /// names of it.
    pub fn may_take_place(&self, path: &str) -> Result<(), u32> {
        match self.loaded_as(path) {
            Some(Kind::Image) if only_name(path) => Err(ERROR_ACCESS_DENIED),
            _ => Ok(()),
        }
    }

    /// The files loaded by the names `gone` picks lost them. An image is
    /// loaded still by another name: its last one is not taken away
    /// ([`may_remove`](Self::may_remove), [`may_take_place`](Self::may_take_place)).
    /// A file kept by its path has no other, and a data file may have lost
    /// its last: its number may be another file's next, so it is let go.
    fn loaded_names_gone(&mut self, gone: impl Fn(&Held, &str, &str) -> bool) {
        self.loaded.retain_mut(|held| {
            let Some((name, path)) = &held.at else { return true };
            if !gone(held, name, path) {
                return true;
            }
            let other_name = held.kind == Kind::Image && held.key != *name;
            held.at = None;
            other_name
        });
    }

    /// `file`'s name was removed.
    pub(super) fn loaded_name_gone(&mut self, file: &File) {
        self.loaded_names_gone(|held, name, _| held.key == file.key && name == file.name);
    }

    /// The files at `paths` are removed as their last handles closed.
    pub(super) fn loaded_doomed(&mut self, paths: &[String]) {
        for path in paths {
            let removed = path_key(path);
            self.loaded_names_gone(|_, _, path| path_key(path) == removed);
        }
    }

    /// What was `from` (a file, or a folder some loaded files are in) is
    /// at host path `to` now.
    pub(super) fn loaded_moved(&mut self, from: &File, to: &str) {
        if self.loaded.is_empty() {
            return;
        }
        // What it took the place of is gone.
        let place = File::of(to).name;
        if place != from.name {
            self.loaded_names_gone(|_, name, _| name == place);
        }
        for held in &mut self.loaded {
            let Some((name, path)) = &held.at else { continue };
            // The parts of its path below what was moved.
            let below = match name.strip_prefix(from.name.as_str()) {
                Some("") if held.key != from.key => continue,
                Some("") => 0,
                Some(rest) if rest.starts_with('/') => rest.matches('/').count(),
                _ => continue,
            };
            let parts: Vec<&str> = path.split(['/', '\\']).collect();
            let mut path = to.to_owned();
            for part in &parts[parts.len() - below.min(parts.len())..] {
                path.push('/');
                path.push_str(part);
            }
            let file = File::of(&path);
            held.key = file.key;
            held.at = Some((file.name, path));
        }
    }
}

/// The host file of the program at guest path `program` as `token`'s
/// process runs it.
fn program_file(token: &crate::win32::security::Token, program: &[u8]) -> Option<String> {
    // (A sandbox's restricted token is not what a program is read with.)
    let mut token = token.clone();
    token.limits = Default::default();
    let host = crate::win32::crt::resolve_as(&token, program, crate::win32::security::FileOp::Read).ok()?;
    Some(host.to_string_lossy().into_owned())
}

/// Process `pid`, running as `token`, runs the program at guest path
/// `program`: its file is loaded until the process ends. (Said as the
/// process is made and again as it starts: a program renamed in between
/// stays the file it was.)
pub fn runs(pid: u32, token: &crate::win32::security::Token, program: &[u8]) {
    if with(|s| s.loaded.iter().any(|held| held.loader == (pid, PROGRAM))) {
        return;
    }
    if let Some(file) = program_file(token, program) {
        with(|s| s.hold(&file, (pid, PROGRAM), Kind::Image));
    }
}

/// Process `pid` started with the DLL at guest path `dll` mapped at
/// `base`: its file is loaded until the process ends.
pub fn started_with(pid: u32, base: u32, dll: &[u8]) {
    if let Some(host) = crate::win32::crt::host_path(dll) {
        with(|s| s.hold(&host.to_string_lossy(), (pid, base), Kind::Image));
    }
}

/// Whether the program at guest path `program` may be started
/// ([`Shares::may_load`]).
pub fn may_run(token: &crate::win32::security::Token, program: &[u8]) -> Result<(), u32> {
    program_file(token, program).map_or(Ok(()), |file| with(|s| s.may_load(&file)))
}

#[cfg(test)]
#[path = "loaded_tests.rs"]
mod tests;
