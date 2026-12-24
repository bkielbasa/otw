//! What `fs`'s changes to folders tell the folder watches (`fs_watch`,
//! #1831). Each call of `fs` that changes a folder makes one [`Told`] as
//! it starts: it looks at what is there before (only while a folder is
//! watched) and, when it goes at the end of the call, at what is there
//! after, and tells the watches what changed. So whether the call worked
//! is what the drive says, and `fs` needs one line per call.

use alloc::string::String;

use super::system;
use crate::fs_watch;

/// What a call is about to change.
enum What {
    /// A file written whole or written back: made if it was not there,
    /// else changed (its size too, if that changed).
    Write { size: Option<u64> },
    /// A folder made.
    Folder,
    /// A file or folder deleted (whether it was a folder).
    Remove { directory: bool },
    /// Renamed or moved to `to` (whether it is a folder, whether a file
    /// of that name was there).
    Rename { to: String, directory: bool, replaced: bool },
    /// A name made for a file (a hard link).
    Link,
    /// Its attributes set (what they were).
    Attributes { before: u32 },
    /// Its times set (the FILE_NOTIFY_CHANGE_* bits of those given).
    Times { bits: u32 },
}

pub struct Told {
    path: String,
    what: Option<What>,
}

impl Told {
    fn new(path: &str, what: impl FnOnce() -> Option<What>) -> Self {
        let what = if fs_watch::any() { what() } else { None };
        Self { path: String::from(path), what }
    }

    pub fn write(path: &str) -> Self {
        Self::new(path, || Some(What::Write { size: system().info(path).map(|info| info.size) }))
    }

    pub fn create_dir(path: &str) -> Self {
        Self::new(path, || system().info(path).is_none().then_some(What::Folder))
    }

    pub fn remove(path: &str) -> Self {
        Self::new(path, || system().info(path).map(|info| What::Remove { directory: info.directory }))
    }

    pub fn rename(from: &str, to: &str) -> Self {
        Self::new(from, || {
            // (Another file of that name replaced: deleted first.)
            let replaced = fs_watch::key(from) != fs_watch::key(to) && system().info(to).is_some();
            system().info(from).map(|info| What::Rename { to: String::from(to), directory: info.directory, replaced })
        })
    }

    pub fn link(link: &str) -> Self {
        Self::new(link, || system().info(link).is_none().then_some(What::Link))
    }

    pub fn attributes(path: &str) -> Self {
        Self::new(path, || system().info(path).map(|info| What::Attributes { before: info.attributes }))
    }

    pub fn times(path: &str, created: bool, accessed: bool, written: bool) -> Self {
        let bits = if created { fs_watch::CREATION } else { 0 } | if accessed { fs_watch::LAST_ACCESS } else { 0 } | if written { fs_watch::LAST_WRITE } else { 0 };
        Self::new(path, || (bits != 0).then_some(What::Times { bits }))
    }
}

impl Drop for Told {
    fn drop(&mut self) {
        let Some(what) = self.what.take() else { return };
        let path = self.path.as_str();
        let after = system().info(path);
        match what {
            What::Write { size: None } if after.is_some() => fs_watch::added(path, false),
            What::Write { size: Some(before) } => {
                if let Some(after) = after {
                    let size = if after.size != before { fs_watch::SIZE } else { 0 };
                    fs_watch::modified(path, fs_watch::LAST_WRITE | size);
                }
            }
            What::Folder if after.as_ref().is_some_and(|info| info.directory) => fs_watch::added(path, true),
            What::Link if after.is_some() => fs_watch::added(path, false),
            What::Remove { directory } if after.is_none() => fs_watch::removed(path, directory),
            What::Rename { to, directory, replaced } => {
                // (A new spelling of the same name: the old one is there.)
                let moved = (after.is_none() || fs_watch::key(path) == fs_watch::key(&to)) && system().info(&to).is_some();
                if moved {
                    fs_watch::renamed(path, &to, directory, replaced);
                }
            }
            What::Attributes { before } => {
                if after.as_ref().is_some_and(|info| info.attributes != before) {
                    fs_watch::modified(path, fs_watch::ATTRIBUTES);
                }
            }
            What::Times { bits } if after.is_some() => fs_watch::modified(path, bits),
            _ => {}
        }
    }
}
