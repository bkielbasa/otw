//! Letting go of the drives a disk's partitions are open as (D: and on),
//! before the whole disk is erased (#2275): what is decided and in which
//! order ([`release`]), over what the kernel does ([`Drives`]); and the
//! gate every read and write of such a volume passes ([`Gated`]), shut
//! for good when its drive is closed, so that nothing of a closed drive
//! is read or written into what is OTW's new partition by then.
//!
//! The order:
//! 1. only the drives the user was told about and agreed to lose
//!    (a drive the plan does not name stops everything);
//! 2. what open files hold back is written out, then the drives are
//!    hidden: no path on them opens any more;
//! 3. a file a program still has open there (or a program started from
//!    there) refuses the whole thing, by name — the drives are shown
//!    again and nothing was lost;
//! 4. the disk is flushed, each drive closed (its gate shut), and the
//!    disk flushed again. From here the drives are gone until a restart.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{string::String, sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicBool, Ordering};

use super::plan::{drives_text, Mode, Plan};
use crate::fat32::{Fat32Error, Volume};

/// A file on a drive that something has open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InUse {
    /// The program's name (`NOTEPAD.EXE`), or "OTW" for the system's own.
    pub program: String,
    /// The file, as the user knows it (`D:\Folder\File.txt`).
    pub file: String,
}

/// `path` as it lies on drive `letter` (`Folder\File.txt`; empty for the
/// drive itself), or None for a path elsewhere. A path as the kernel
/// names it (`/D/Folder/File.txt`) or as Windows does (`D:\Folder`,
/// `\??\D:\Folder`), in any case.
fn within(letter: u8, path: &str) -> Option<String> {
    let path = path.replace('/', "\\");
    let path = path.strip_prefix("\\??\\").unwrap_or(&path);
    let bytes = path.as_bytes();
    let rest = if bytes.len() >= 2 && bytes[0].eq_ignore_ascii_case(&letter) && bytes[1] == b':' {
        &path[2..]
    } else if bytes.len() >= 2 && bytes[0] == b'\\' && bytes[1].eq_ignore_ascii_case(&letter) {
        &path[2..]
    } else {
        return None;
    };
    (rest.is_empty() || rest.starts_with('\\')).then(|| rest.trim_start_matches('\\').into())
}

/// What is in use on drive `letter`, each file once:
/// - `handles`: the files programs have open, each with its program's
///   name;
/// - `programs`: the programs that run, each with the files it was
///   loaded from (its own and its libraries'): they are read from
///   their drive as the program runs;
/// - `system`: the files open in OTW itself (which include the
///   programs'): those of no program are named as OTW's.
pub fn in_use(letter: u8, handles: &[(String, String)], programs: &[(String, Vec<String>)], system: &[String]) -> Vec<InUse> {
    let shown = |rest: String| format!("{}:\\{rest}", letter.to_ascii_uppercase() as char);
    let mut found: Vec<(String, InUse)> = Vec::new();
    let mut add = |program: &str, path: &str| {
        if let Some(rest) = within(letter, path) {
            let lower = rest.to_lowercase();
            let known = found.iter().any(|(file, open)| *file == lower && (open.program == program || program == SYSTEM));
            if !known {
                found.push((lower, InUse { program: program.into(), file: shown(rest) }));
            }
        }
    };
    for (program, path) in handles {
        add(program, path);
    }
    for (program, files) in programs {
        for path in files {
            add(program, path);
        }
    }
    for path in system {
        add(SYSTEM, path);
    }
    found.into_iter().map(|(_, open)| open).collect()
}

/// Who has a file open that no program has: the system itself.
pub const SYSTEM: &str = "OTW";

/// What the kernel does about the drives of the disk to be erased.
pub trait Drives {
    /// What open files hold back is written to their drives.
    fn write_back(&self);
    /// No path on the drive opens from now (`hidden`), or again.
    fn hide(&self, letter: u8, hidden: bool);
    /// The files open on the drive, and the programs started from it.
    fn in_use(&self, letter: u8) -> Vec<InUse>;
    /// The drive's volume takes no read and no write ever again, and
    /// the drive's letter is gone.
    fn close(&self, letter: u8);
    /// What was written to the disk is on its medium.
    fn flush(&self) -> Result<(), &'static str>;
}

/// Why the drives were not let go of. Nothing was closed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
    /// Drives of the disk the plan does not name: the user was not asked
    /// about them.
    NotAgreed(Vec<u8>),
    /// Files are open there: the first, and how many more.
    InUse { letter: u8, first: InUse, more: usize },
    Disk(&'static str),
}

impl Kept {
    pub fn text(&self) -> String {
        match self {
            Self::NotAgreed(letters) => format!("This disk holds {} of the running OTW, which the summary did not say. Nothing was written: choose the disk again.", drives_text(letters)),
            Self::InUse { letter, first, more } => {
                let others = match more {
                    0 => String::new(),
                    1 => " and 1 more file".into(),
                    more => format!(" and {more} more files"),
                };
                format!(
                    "{} has {} open{others}, so drive {}: cannot be closed. Nothing was written and the drive is still there: close the program, then install again.",
                    first.program, first.file, *letter as char
                )
            }
            Self::Disk(why) => format!("The disk could not be flushed before its drives were closed ({why}). Nothing was written."),
        }
    }
}

/// What `plan` asks for before its first write to a disk whose partitions
/// are open as `mounted`: an install into the free space touches no
/// partition that is there, so the drives stay as they are; one of the
/// whole disk lets go of them all ([`release`]).
pub fn release_for(plan: &Plan, drives: &dyn Drives, mounted: &[u8]) -> Result<(), Kept> {
    match plan.mode {
        Mode::FreeSpace => Ok(()),
        Mode::WholeDisk => release(drives, mounted, &plan.closes),
    }
}

/// Let go of the drives `mounted` (the letters the disk's partitions are
/// open as), of which the user agreed to lose `agreed`.
pub fn release(drives: &dyn Drives, mounted: &[u8], agreed: &[u8]) -> Result<(), Kept> {
    let unasked: Vec<u8> = mounted.iter().copied().filter(|letter| !agreed.contains(letter)).collect();
    if !unasked.is_empty() {
        return Err(Kept::NotAgreed(unasked));
    }
    if mounted.is_empty() {
        return Ok(());
    }
    drives.write_back();
    for &letter in mounted {
        drives.hide(letter, true);
    }
    let show_again = |why: Kept| {
        for &letter in mounted {
            drives.hide(letter, false);
        }
        Err(why)
    };
    for &letter in mounted {
        let mut open = drives.in_use(letter);
        if !open.is_empty() {
            let first = open.remove(0);
            return show_again(Kept::InUse { letter, first, more: open.len() });
        }
    }
    if let Err(why) = drives.flush() {
        return show_again(Kept::Disk(why));
    }
    for &letter in mounted {
        drives.close(letter);
    }
    // (Nothing is lost by a flush that fails now: the disk is erased.)
    let _ = drives.flush();
    Ok(())
}

/// Whether a volume may still be used: open until [`Gate::shut`].
#[derive(Debug, Default)]
pub struct Gate(AtomicBool);

impl Gate {
    pub fn new() -> Arc<Self> {
        Arc::new(Self(AtomicBool::new(false)))
    }

    /// For good: there is no opening it again.
    pub fn shut(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_shut(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

const CLOSED: Fat32Error = Fat32Error::Io("the drive was closed: its disk is being erased");

/// A volume behind a [`Gate`]: once the gate is shut every read, write
/// and flush is refused before it reaches the volume.
pub struct Gated<V> {
    volume: V,
    gate: Arc<Gate>,
}

impl<V: Volume> Gated<V> {
    pub fn new(volume: V, gate: Arc<Gate>) -> Self {
        Self { volume, gate }
    }

    fn open(&self) -> Result<&V, Fat32Error> {
        if self.gate.is_shut() {
            return Err(CLOSED);
        }
        Ok(&self.volume)
    }
}

impl<V: Volume> Volume for Gated<V> {
    fn size(&self) -> u64 {
        self.volume.size()
    }

    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<(), Fat32Error> {
        self.open()?.read_at(offset, buffer)
    }

    fn writable(&self) -> bool {
        !self.gate.is_shut() && self.volume.writable()
    }

    fn write_at(&self, offset: u64, data: &[u8]) -> Result<(), Fat32Error> {
        self.open()?.write_at(offset, data)
    }

    fn flush(&self) -> Result<(), Fat32Error> {
        self.open()?.flush()
    }

    fn sync(&self) -> Result<(), Fat32Error> {
        self.open()?.sync()
    }

    fn lost_writes(&self) -> bool {
        self.open().is_ok_and(|volume| volume.lost_writes())
    }

    fn prefetch(&self, offset: u64, length: u64) {
        if let Ok(volume) = self.open() {
            volume.prefetch(offset, length);
        }
    }
}
