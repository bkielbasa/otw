//! Drive C:'s own folders as the drive spells them (#2270). On a host whose
//! names have case, a drive with `Windows` (a copy of a real Windows drive)
//! must not get a `WINDOWS` beside it: what OTW makes and reads by its own
//! spelling goes through here. (A program's paths match any case already,
//! `paths::stored_names`.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::path::{Path, PathBuf};

/// The Windows folder of the drive whose folder is `root`: the one holding
/// OTW's registry (a drive that has both kept it in `WINDOWS`), else the
/// one there is in any case, else `WINDOWS`. Looked for once per drive
/// (every registry call asks).
pub fn windows_folder(root: &Path) -> PathBuf {
    static FOUND: std::sync::Mutex<Vec<(PathBuf, PathBuf)>> = std::sync::Mutex::new(Vec::new());
    let mut found = FOUND.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, folder)) = found.iter().find(|(at, _)| **at == *root) {
        return folder.clone();
    }
    let ours = root.join("WINDOWS");
    let folder = if ours.join("REGISTRY.REG").exists() {
        ours
    } else {
        let there = root.join(&super::paths::stored_names(root, &["WINDOWS"])[0]);
        // Not there yet: not remembered, as it may be made in any case.
        if !there.is_dir() {
            return ours;
        }
        there
    };
    found.push((root.to_path_buf(), folder.clone()));
    folder
}

/// The host file of `path` (`/` between its names) under `root`, each name
/// spelled as its folder has it when it is there, else as given.
pub fn drive_file(root: &Path, path: &str) -> PathBuf {
    let mut names: Vec<&str> = path.split('/').collect();
    let mut folder = root.to_path_buf();
    if names.first().is_some_and(|top| top.eq_ignore_ascii_case("WINDOWS")) {
        folder = windows_folder(root);
        names.remove(0);
    }
    for name in super::paths::stored_names(&folder, &names) {
        folder.push(name);
    }
    folder
}
