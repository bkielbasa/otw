//! A volume's folders and files copied to another, a few megabytes at a
//! time, with the SHA-256 of what each file was read as kept; and those
//! files read back from the disk and compared ([`verify`]).
//!
//! The source is the running system's own drive: a file may change
//! while it is copied. A file whose directory entry is not the same
//! after the copy as before is copied again; one that keeps changing
//! fails the install.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{string::String, vec, vec::Vec};

use crate::fat32::{Fat32Entry, Fat32Error, Fat32FileSystem, KEPT_ATTRIBUTES};
use crate::update::sha256::Sha256;

/// How much of a file is read and written at a time.
pub const CHUNK: usize = 4 << 20;
/// How often a file that changed while it was copied is copied again.
const TRIES: usize = 3;

/// A file copied: its path on both volumes, its size and what it hashed
/// to as read from the source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copied {
    pub path: String,
    pub size: u64,
    pub sha256: [u8; 32],
}

/// Why a copy stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CopyError {
    /// The one who asked stopped it.
    Cancelled,
    /// Reading the running system's volume: the path, and why.
    Source(String, Fat32Error),
    /// Writing the new volume.
    Target(String, Fat32Error),
    /// A file that was not the same twice in a row.
    Changing(String),
    /// A file read back from the new disk is not what was written.
    Differs(String),
}

impl CopyError {
    pub fn text(&self) -> String {
        match self {
            Self::Cancelled => "The install was stopped.".into(),
            Self::Source(path, error) => format!("{path} could not be read from the running system: {error}."),
            Self::Target(path, Fat32Error::Full) => format!("The new disk is full: {path} does not fit."),
            Self::Target(path, error) => format!("{path} could not be written to the new disk: {error}."),
            Self::Changing(path) => format!("{path} kept changing while it was copied. Close the programs that write to it and try again."),
            Self::Differs(path) => format!("{path} does not read back from the new disk as it was written: the disk may be failing."),
        }
    }
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.into()
    } else {
        format!("{folder}/{name}")
    }
}

/// What of an entry says the file is the same one: where it is, how
/// long, when written.
fn identity(entry: &Fat32Entry) -> (u32, u32, u64) {
    (entry.cluster, entry.size, entry.modified)
}

/// Copy the file `entry` at `path`: its hash, or None when it was not
/// the same file afterwards. `step` is told each chunk's bytes; false
/// from it stops the copy.
fn copy_file(source: &Fat32FileSystem, target: &Fat32FileSystem, path: &str, entry: &Fat32Entry, step: &mut dyn FnMut(&str, u64) -> bool) -> Result<Option<[u8; 32]>, CopyError> {
    let size = entry.size as u64;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; CHUNK.min(size as usize)];
    let mut at = 0u64;
    // An empty file is written once; a longer one chunk by chunk, the
    // first making the file.
    loop {
        let take = ((size - at) as usize).min(CHUNK);
        let chunk = &mut buffer[..take];
        let read = source.read_entry_at(entry, at, chunk).map_err(|e| CopyError::Source(path.into(), e))?;
        if read != take {
            // Shorter than its entry said: it changed under the copy.
            return Ok(None);
        }
        hash.update(chunk);
        let written = if at == 0 { target.write_file(path, chunk) } else { target.write_parts(path, at + take as u64, &[(at, chunk)]) };
        written.map_err(|e| CopyError::Target(path.into(), e))?;
        at += take as u64;
        if !step(path, take as u64) {
            return Err(CopyError::Cancelled);
        }
        if at >= size {
            break;
        }
    }
    let same = source.entry(path).is_ok_and(|now| identity(&now) == identity(entry));
    Ok(same.then(|| hash.finish()))
}

/// Copy everything on `source` to `target` (an empty volume), but the
/// paths `skip` names (as `EFI/OTW/STAGED.EFI`, any case). The files
/// copied, for [`verify`].
pub fn copy_tree(source: &Fat32FileSystem, target: &Fat32FileSystem, skip: &dyn Fn(&str) -> bool, step: &mut dyn FnMut(&str, u64) -> bool) -> Result<Vec<Copied>, CopyError> {
    let mut copied = Vec::new();
    let mut folders = vec![String::new()];
    while let Some(folder) = folders.pop() {
        let entries = source.list(&folder).map_err(|e| CopyError::Source(folder.clone(), e))?;
        for entry in entries {
            if entry.name == "." || entry.name == ".." {
                continue;
            }
            let path = join(&folder, &entry.name);
            if skip(&path) {
                continue;
            }
            let target_error = |e: Fat32Error| CopyError::Target(path.clone(), e);
            if entry.is_directory() {
                target.create_dir(&path).map_err(target_error)?;
                folders.push(path.clone());
            } else {
                let mut tries = 0;
                let sha256 = loop {
                    let now = if tries == 0 { entry.clone() } else { source.entry(&path).map_err(|e| CopyError::Source(path.clone(), e))? };
                    if let Some(hash) = copy_file(source, target, &path, &now, step)? {
                        break (now.size as u64, hash);
                    }
                    tries += 1;
                    if tries == TRIES {
                        return Err(CopyError::Changing(path));
                    }
                };
                copied.push(Copied { path: path.clone(), size: sha256.0, sha256: sha256.1 });
            }
            // As it was: read-only, hidden, system; and its times,
            // where the source says them.
            if entry.attributes & KEPT_ATTRIBUTES != 0 {
                target.set_attributes(&path, entry.attributes).map_err(target_error)?;
            }
            let (created, accessed, written) = entry.file_times();
            let said = |time: u64| (time != 0).then_some(time);
            // A time FAT does not keep is no reason to stop.
            let _ = target.set_times(&path, said(created), said(accessed), said(written));
        }
    }
    Ok(copied)
}

/// The bytes the files and folders of `source` take on it, but those
/// `skip` names: what [`copy_tree`] will copy, for the progress shown.
pub fn tree_bytes(source: &Fat32FileSystem, skip: &dyn Fn(&str) -> bool) -> Result<u64, CopyError> {
    let mut bytes = 0;
    let mut folders = vec![String::new()];
    while let Some(folder) = folders.pop() {
        for entry in source.list(&folder).map_err(|e| CopyError::Source(folder.clone(), e))? {
            let path = join(&folder, &entry.name);
            if entry.name == "." || entry.name == ".." || skip(&path) {
                continue;
            }
            if entry.is_directory() {
                folders.push(path);
            } else {
                bytes += entry.size as u64;
            }
        }
    }
    Ok(bytes)
}

/// Read each of `files` back from `target` (a volume read straight from
/// the disk, through no cache) and compare its size and SHA-256.
pub fn verify(target: &Fat32FileSystem, files: &[Copied], step: &mut dyn FnMut(&str, u64) -> bool) -> Result<(), CopyError> {
    let mut buffer = vec![0u8; CHUNK];
    for file in files {
        let differs = || CopyError::Differs(file.path.clone());
        let entry = target.entry(&file.path).map_err(|_| differs())?;
        if entry.is_directory() || entry.size as u64 != file.size {
            return Err(differs());
        }
        let mut hash = Sha256::new();
        let mut at = 0u64;
        while at < file.size {
            let take = ((file.size - at) as usize).min(CHUNK);
            let read = target.read_entry_at(&entry, at, &mut buffer[..take]).map_err(|_| differs())?;
            if read != take {
                return Err(differs());
            }
            hash.update(&buffer[..take]);
            at += take as u64;
            if !step(&file.path, take as u64) {
                return Err(CopyError::Cancelled);
            }
        }
        if hash.finish() != file.sha256 {
            return Err(differs());
        }
    }
    Ok(())
}
