//! Where tasks are kept: as on Windows, one XML file per task under
//! `C:\Windows\System32\Tasks`, in a folder for each task folder
//! (`\Mozilla\Firefox Default Browser Agent 308046B0AF4A39CB` is the file
//! `C:\Windows\System32\Tasks\Mozilla\Firefox Default Browser Agent
//! 308046B0AF4A39CB`). When each task was registered and last ran is kept
//! beside Windows' own record of the tree, in
//! `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Schedule\TaskCache\Tree\<path>`
//! (`Registered`, `LastRun`: REG_QWORD Unix seconds).
//!
//! Paths are Task Scheduler paths: `\` the root folder, `\Mozilla` a
//! folder in it, names compared without regard to case.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::path::PathBuf;

use super::task::{self, TaskDef};
use crate::win32::registry;

/// The tasks folder on drive C:.
pub const FOLDER: &str = "C:\\Windows\\System32\\Tasks";
const TREE: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Schedule\\TaskCache\\Tree";
const REG_QWORD: u32 = 11;

/// A path's parts (`\Mozilla\Task` → `["Mozilla", "Task"]`), or None for
/// one with an empty or dotted part.
pub fn parts(path: &str) -> Option<Vec<String>> {
    let parts: Vec<String> = path.split(['\\', '/']).filter(|p| !p.is_empty()).map(str::to_owned).collect();
    if parts.iter().any(|p| p == "." || p == ".." || p.contains([':', '*', '?', '"', '<', '>', '|'])) {
        return None;
    }
    Some(parts)
}

/// A path in its usual form: `\` and the parts.
pub fn normal(parts: &[String]) -> String {
    format!("\\{}", parts.join("\\"))
}

/// `relative` from folder `base` (absolute when it starts with `\`).
pub fn join(base: &str, relative: &str) -> Option<String> {
    let mut all = if relative.starts_with(['\\', '/']) { Vec::new() } else { parts(base)? };
    all.extend(parts(relative)?);
    Some(normal(&all))
}

fn host(path: &str) -> Option<PathBuf> {
    let mut guest = String::from(FOLDER);
    for part in parts(path)? {
        guest.push('\\');
        guest.push_str(&part);
    }
    crate::win32::crt::host_path(guest.as_bytes())
}

pub fn folder_exists(path: &str) -> bool {
    parts(path).is_some_and(|p| p.is_empty()) || host(path).is_some_and(|h| h.is_dir())
}

pub fn task_exists(path: &str) -> bool {
    parts(path).is_some_and(|p| !p.is_empty()) && host(path).is_some_and(|h| h.is_file())
}

/// Make a folder (and the tasks folder, the first time).
pub fn create_folder(path: &str) -> bool {
    host(path).is_some_and(|h| std::fs::create_dir_all(h).is_ok())
}

/// Entries of a folder: (name, is a folder), sorted by name.
fn entries(path: &str) -> Vec<(String, bool)> {
    let Some(dir) = host(path) else { return Vec::new() };
    let Ok(read) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut found: Vec<(String, bool)> = read
        .filter_map(Result::ok)
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().map(|t| t.is_dir()).unwrap_or(false)))
        .collect();
    found.sort_by_key(|(name, _)| name.to_ascii_lowercase());
    found
}

/// The tasks in a folder (their names).
pub fn tasks(path: &str) -> Vec<String> {
    entries(path).into_iter().filter(|(_, dir)| !dir).map(|(name, _)| name).collect()
}

/// The folders in a folder (their names).
pub fn folders(path: &str) -> Vec<String> {
    entries(path).into_iter().filter(|(_, dir)| *dir).map(|(name, _)| name).collect()
}

/// Every task, in every folder: (path, definition).
pub fn all() -> Vec<(String, TaskDef)> {
    let mut out = Vec::new();
    let mut pending = vec![String::from("\\")];
    while let Some(folder) = pending.pop() {
        for name in tasks(&folder) {
            let Some(path) = join(&folder, &name) else { continue };
            if let Some(def) = read(&path) {
                out.push((path, def));
            }
        }
        for name in folders(&folder) {
            if let Some(path) = join(&folder, &name) {
                pending.push(path);
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Delete an empty folder (Err: not there, or not empty; Windows'
/// ERROR_FILE_NOT_FOUND, ERROR_DIR_NOT_EMPTY).
pub fn delete_folder(path: &str) -> Result<(), u32> {
    if parts(path).is_none_or(|p| p.is_empty()) || !folder_exists(path) {
        return Err(2);
    }
    if !entries(path).is_empty() {
        return Err(145);
    }
    let dir = host(path).ok_or(2u32)?;
    std::fs::remove_dir(dir).map_err(|_| 5u32)?;
    registry::delete_key(&tree_key(path));
    Ok(())
}

/// The task file's bytes.
pub fn read_xml(path: &str) -> Option<Vec<u8>> {
    if !task_exists(path) {
        return None;
    }
    std::fs::read(host(path)?).ok()
}

pub fn read(path: &str) -> Option<TaskDef> {
    task::from_xml(&read_xml(path)?)
}

/// Write a task's file (its folder must be there), keeping its times.
pub fn rewrite(path: &str, def: &TaskDef) -> bool {
    let Some(file) = host(path) else { return false };
    // The tasks folder itself is made with its first task.
    if parts(path).is_some_and(|p| p.len() == 1) {
        let _ = host("\\").map(std::fs::create_dir_all);
    }
    if !file.parent().is_some_and(|p| p.is_dir()) {
        return false;
    }
    let mut def = def.clone();
    def.registration.set("URI", Some(path.to_owned()));
    std::fs::write(&file, task::utf16_file(&task::to_xml(&def))).is_ok()
}

/// Register a task: write it, noting when.
pub fn write(path: &str, def: &TaskDef, now: i64) -> bool {
    if !rewrite(path, def) {
        return false;
    }
    let key = tree_key(path);
    registry::set(&key, "Registered", REG_QWORD, &now.to_le_bytes());
    registry::delete_value(&key, "LastRun");
    true
}

pub fn delete(path: &str) -> bool {
    let removed = task_exists(path) && host(path).is_some_and(|h| std::fs::remove_file(h).is_ok());
    if removed {
        registry::delete_key(&tree_key(path));
    }
    removed
}

fn tree_key(path: &str) -> String {
    let mut key = String::from(TREE);
    for part in parts(path).unwrap_or_default() {
        key.push('\\');
        key.push_str(&part);
    }
    key
}

fn qword(path: &str, value: &str) -> Option<i64> {
    let (_, data) = registry::query(&tree_key(path), value)?;
    Some(i64::from_le_bytes(data.get(..8)?.try_into().ok()?))
}

/// When the task last ran, or (before it first did) was registered.
pub fn since(path: &str) -> Option<i64> {
    qword(path, "LastRun").or_else(|| qword(path, "Registered"))
}

pub fn last_run(path: &str) -> Option<i64> {
    qword(path, "LastRun")
}

pub fn set_last_run(path: &str, at: i64) {
    registry::set(&tree_key(path), "LastRun", REG_QWORD, &at.to_le_bytes());
}

#[cfg(test)]
pub mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// A test's own drive C: (removed when dropped).
    pub struct Drive(pub PathBuf);

    impl Drive {
        pub fn new(tag: &str) -> Self {
            let root = std::env::temp_dir().join(format!("otw-taskschd-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
            crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
            Self(root)
        }
    }

    impl Drop for Drive {
        fn drop(&mut self) {
            crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn paths_join_from_their_folder() {
        assert_eq!(join("\\", "Mozilla").as_deref(), Some("\\Mozilla"));
        assert_eq!(join("\\Mozilla", "Task").as_deref(), Some("\\Mozilla\\Task"));
        assert_eq!(join("\\Mozilla", "\\Other\\Task").as_deref(), Some("\\Other\\Task"));
        assert_eq!(join("\\", "\\").as_deref(), Some("\\"));
        assert_eq!(join("\\", "..\\x"), None);
    }

    #[test]
    fn tasks_are_files_in_folders_of_the_tasks_folder() {
        let drive = Drive::new("store");
        assert!(folder_exists("\\"));
        assert!(!folder_exists("\\Mozilla"));
        assert!(create_folder("\\Mozilla"));
        assert!(folder_exists("\\mozilla"), "any case");
        let def = super::super::task::tests_support::task();
        assert!(write("\\Mozilla\\Agent 1", &def, 1000));
        assert!(!write("\\Nowhere\\Agent", &def, 1000), "no such folder");
        let _ = &drive;
        let file = crate::win32::crt::host_path(b"C:\\Windows\\System32\\Tasks\\Mozilla\\Agent 1").unwrap();
        let bytes = std::fs::read(&file).unwrap();
        assert_eq!(&bytes[..2], &[0xFF, 0xFE], "UTF-16, as Windows writes them");
        assert_eq!(tasks("\\Mozilla"), vec!["Agent 1".to_string()]);
        assert_eq!(folders("\\"), vec!["Mozilla".to_string()]);
        let back = read("\\Mozilla\\Agent 1").unwrap();
        assert_eq!(back.registration.get("URI"), Some("\\Mozilla\\Agent 1"));
        assert_eq!(back.actions, def.actions);
        assert_eq!(all().len(), 1);
        // Run times.
        assert_eq!(since("\\Mozilla\\Agent 1"), Some(1000));
        set_last_run("\\Mozilla\\Agent 1", 2000);
        assert_eq!(since("\\Mozilla\\Agent 1"), Some(2000));
        // A folder with a task in it stays.
        assert_eq!(delete_folder("\\Mozilla"), Err(145));
        assert!(delete("\\Mozilla\\Agent 1"));
        assert!(!delete("\\Mozilla\\Agent 1"));
        assert_eq!(since("\\Mozilla\\Agent 1"), None);
        assert_eq!(delete_folder("\\Mozilla"), Ok(()));
        assert_eq!(delete_folder("\\Mozilla"), Err(2));
        assert_eq!(delete_folder("\\"), Err(2));
    }
}
