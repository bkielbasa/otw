//! The volume the shell browses: the host directory behind guest drive C:
//! (writable, the same files programs open and save) or a FAT32 disk image
//! (read-only).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use crate::fat32::Fat32FileSystem;
use crate::win32::collate;

/// A path on the volume as its components, root first. Empty is the root
/// of drive C:; a first component `D:` is another drive's root, and
/// [`COMPUTER`] alone is My Computer (the drives).
pub type VolPath = Vec<String>;

/// The path of My Computer, the folder of drives.
pub const COMPUTER: &str = "::";

/// The other drive a path is on (`D:` to `Z:`), and the rest of it.
fn other_drive(path: &[String]) -> Option<(u8, &[String])> {
    let first = path.first()?.as_bytes();
    let letter = first.first()?.to_ascii_uppercase();
    (first.len() == 2 && first[1] == b':' && (b'D'..=b'Z').contains(&letter)).then(|| (letter, &path[1..]))
}

/// The drive a name in My Computer stands for: `D:` or `Label (D:)`.
fn drive_named(name: &str) -> Option<u8> {
    let name = name.strip_suffix(')').map(|n| n.rsplit_once('(').map(|(_, l)| l).unwrap_or(n)).unwrap_or(name);
    let bytes = name.as_bytes();
    (bytes.len() == 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic()).then(|| bytes[0].to_ascii_uppercase())
}

/// The name My Computer gives a drive.
pub fn drive_name(letter: u8, label: &str) -> String {
    let label = if label.trim().is_empty() { "Local Disk" } else { label.trim() };
    format!("{label} ({}:)", letter as char)
}

#[derive(Clone)]
pub enum Volume {
    Host(PathBuf),
    Image(Rc<Fat32FileSystem>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
}

const READ_ONLY: &str = "The disk is write-protected.";

/// `\A\B` (or `\` for the root).
pub fn path_text(path: &[String]) -> String {
    format!("\\{}", path.join("\\"))
}

/// Parse `C:\A\B`, `\A\B`, `A/B` into components.
pub fn parse_path(text: &str) -> VolPath {
    let text = text.trim().trim_matches('"');
    let rest = if text.len() >= 2 && text.as_bytes()[1] == b':' {
        &text[2..]
    } else {
        text
    };
    let mut parts: VolPath = Vec::new();
    for part in rest.split(['\\', '/']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part.to_string()),
        }
    }
    parts
}

/// A program's path (`C:\WINDOWS`, `D:\setup`) as the shell keeps it:
/// drive C:'s from its root, another drive's under its letter.
pub fn from_guest(text: &str) -> VolPath {
    let text = text.trim().trim_matches('"');
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() && !bytes[0].eq_ignore_ascii_case(&b'C') {
        let mut out = vec![format!("{}:", bytes[0].to_ascii_uppercase() as char)];
        out.extend(parse_path(&text[2..]));
        return out;
    }
    parse_path(text)
}

pub fn join(dir: &[String], name: &str) -> VolPath {
    let mut path = dir.to_vec();
    path.push(name.to_string());
    path
}

/// File-name extension in upper case, without the dot.
pub fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_uppercase())
        .unwrap_or_default()
}

/// Check a new file name the way Windows does.
pub fn validate_name(name: &str) -> Result<String, String> {
    let name = name.trim().trim_end_matches(['.', ' ']).to_string();
    if name.is_empty() {
        return Err("You must type a filename.".into());
    }
    if name
        .chars()
        .any(|c| "\\/:*?\"<>|".contains(c) || (c as u32) < 32)
    {
        return Err(
            "A filename cannot contain any of the following characters:\n\\ / : * ? \" < > |"
                .into(),
        );
    }
    Ok(name)
}

impl Volume {
    /// The host directory backing guest drive C:.
    pub fn drive_c() -> Self {
        Self::Host(crate::win32::crt::drive_root())
    }

    pub fn writable(&self) -> bool {
        matches!(self, Self::Host(_))
    }

    /// The drives My Computer shows (letter and name): C:, and those
    /// after it.
    pub fn drives(&self) -> Vec<(u8, String)> {
        let mut drives = vec![(b'C', drive_name(b'C', ""))];
        if let Self::Host(_) = self {
            let mask = crate::win32::crt::drive_letters();
            for letter in b'D'..=b'Z' {
                if mask & 1 << (letter - b'A') != 0 {
                    drives.push((letter, drive_name(letter, &crate::win32::crt::drive_file_system(letter).1)));
                }
            }
        }
        drives
    }

    /// Where My Computer opens: the drives when there are several, drive
    /// C: otherwise.
    pub fn computer(&self) -> VolPath {
        if self.drives().len() > 1 { vec![COMPUTER.to_string()] } else { Vec::new() }
    }

    pub fn is_computer(path: &[String]) -> bool {
        path.len() == 1 && path[0] == COMPUTER
    }

    /// A drive's root, or My Computer: nothing to rename or delete.
    pub fn is_root(path: &[String]) -> bool {
        path.is_empty() || Self::is_computer(path) || other_drive(path).is_some_and(|(_, rest)| rest.is_empty())
    }

    /// A path as the shell keeps it: a drive picked in My Computer is that
    /// drive's root (C: is the empty path).
    pub fn normalize(path: VolPath) -> VolPath {
        if path.len() < 2 || path[0] != COMPUTER {
            return path;
        }
        match drive_named(&path[1]) {
            Some(b'C') => path[2..].to_vec(),
            Some(letter) => {
                let mut out = vec![format!("{}:", letter as char)];
                out.extend_from_slice(&path[2..]);
                out
            }
            None => path,
        }
    }

    /// The folder above a path (My Computer above a drive's root, when
    /// there are several drives).
    pub fn parent(&self, path: &[String]) -> Option<VolPath> {
        if Self::is_computer(path) {
            return None;
        }
        if path.is_empty() || other_drive(path).is_some_and(|(_, rest)| rest.is_empty()) {
            let computer = self.computer();
            return (!computer.is_empty()).then_some(computer);
        }
        Some(path[..path.len() - 1].to_vec())
    }

    /// The name a path has in the folder above it (a drive's root: its
    /// name in My Computer).
    pub fn name_in_parent(&self, path: &[String]) -> String {
        let letter = match other_drive(path) {
            Some((letter, [])) => letter,
            _ if path.is_empty() => b'C',
            _ => return path.last().cloned().unwrap_or_default(),
        };
        self.drives().into_iter().find(|(l, _)| *l == letter).map(|(_, name)| name).unwrap_or_default()
    }

    /// What a folder window's title says for a path.
    pub fn title(&self, path: &[String]) -> String {
        if Self::is_computer(path) {
            return "My Computer".into();
        }
        if let Some((letter, rest)) = other_drive(path) {
            return match rest.last() {
                Some(name) => name.clone(),
                None => drive_name(letter, &crate::win32::crt::drive_file_system(letter).1),
            };
        }
        path.last().cloned().unwrap_or_else(|| self.label())
    }

    /// Display name of the volume root.
    pub fn label(&self) -> String {
        match self {
            Self::Host(_) => "(C:)".into(),
            Self::Image(fs) => {
                let label = fs.volume_label().trim().to_string();
                if label.is_empty() {
                    "Disk image".into()
                } else {
                    label
                }
            }
        }
    }

    /// The path a guest program uses for a volume path.
    pub fn guest_path(&self, path: &[String]) -> String {
        if Self::is_computer(path) {
            return "My Computer".into();
        }
        match other_drive(path) {
            Some((letter, rest)) => format!("{}:{}", letter as char, path_text(rest)),
            None => format!("C:{}", path_text(path)),
        }
    }

    /// Resolve a path case-insensitively, like FAT, on the host. To read:
    /// what changes the path goes through [`host_path_to_change`]
    /// (Self::host_path_to_change).
    pub fn host_path(&self, path: &[String]) -> Option<PathBuf> {
        let Self::Host(root) = self else {
            return None;
        };
        if Self::is_computer(path) {
            return None;
        }
        let (mut host, path) = match other_drive(path) {
            Some((letter, rest)) => (crate::win32::crt::drive_letter_root(letter)?, rest),
            None => (root.clone(), path),
        };
        for component in path {
            let matched = fs::read_dir(&host).ok().and_then(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.file_name())
                    .find(|name| name.to_string_lossy().eq_ignore_ascii_case(component))
            });
            match matched {
                Some(name) => host.push(name),
                None => host.push(component),
            }
        }
        Some(host)
    }

    /// [`host_path`](Self::host_path) for a change of the path: on a drive
    /// that only shows a host folder (#894) the folders on the way become
    /// the drive's own first, so that what the shell writes, makes,
    /// renames or deletes there changes the drive and not the host folder
    /// behind its links (#952). A file itself stays a link: what writes
    /// it whole asks [`own_to_replace`](crate::win32::crt::own_to_replace),
    /// and deleting or renaming a link takes or moves the link only.
    pub fn host_path_to_change(&self, path: &[String]) -> Option<PathBuf> {
        let host = self.host_path(path)?;
        crate::win32::crt::own_before_change(&host, false);
        Some(host)
    }

    /// Directory contents: folders first, then files, each by name.
    pub fn list(&self, dir: &[String]) -> Result<Vec<Entry>, String> {
        if Self::is_computer(dir) {
            return Ok(self.drives().into_iter().map(|(_, name)| Entry { name, is_dir: true, size: 0 }).collect());
        }
        let mut entries = match self {
            Self::Host(_) => {
                let host = self.host_path(dir).unwrap_or_default();
                let read = fs::read_dir(&host)
                    .map_err(|_| format!("{} is not accessible.", path_text(dir)))?;
                read.filter_map(Result::ok)
                    .filter_map(|entry| {
                        let name = entry.file_name().to_string_lossy().into_owned();
                        let meta = entry.metadata().ok()?;
                        Some(Entry {
                            name,
                            is_dir: meta.is_dir(),
                            size: if meta.is_dir() { 0 } else { meta.len() },
                        })
                    })
                    .collect::<Vec<_>>()
            }
            Self::Image(fs) => fs
                .list(&path_text(dir))
                .map_err(|error| error.to_string())?
                .into_iter()
                .filter(|entry| entry.name != "." && entry.name != "..")
                .map(|entry| Entry {
                    is_dir: entry.is_directory(),
                    size: entry.size as u64,
                    name: entry.name,
                })
                .collect(),
        };
        // Folders first, then by name as Explorer sorts them (#697).
        entries.sort_by_cached_key(|e| (!e.is_dir, collate::sort_key(&e.name)));
        Ok(entries)
    }

    /// The directory entry for a path (`None` for a missing path; the root
    /// is a directory).
    pub fn entry(&self, path: &[String]) -> Option<Entry> {
        let Some((name, parent)) = path.split_last().filter(|_| !Self::is_root(path)) else {
            return Some(Entry {
                name: String::new(),
                is_dir: true,
                size: 0,
            });
        };
        self.list(parent)
            .ok()?
            .into_iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(name))
    }

    /// The path with each component spelled as stored on the volume.
    pub fn canonical(&self, path: &[String]) -> VolPath {
        let mut out: VolPath = Vec::with_capacity(path.len());
        for component in path {
            let stored = self
                .list(&out)
                .ok()
                .and_then(|entries| {
                    entries
                        .into_iter()
                        .find(|e| e.name.eq_ignore_ascii_case(component))
                })
                .map(|e| e.name)
                .unwrap_or_else(|| component.clone());
            out.push(stored);
        }
        out
    }

    pub fn exists(&self, path: &[String]) -> bool {
        self.entry(path).is_some()
    }

    pub fn is_dir(&self, path: &[String]) -> bool {
        self.entry(path).map(|entry| entry.is_dir).unwrap_or(false)
    }

    pub fn read(&self, path: &[String]) -> Result<Vec<u8>, String> {
        match self {
            Self::Host(_) => fs::read(self.host_path(path).unwrap_or_default())
                .map_err(|error| error.to_string()),
            Self::Image(fs) => fs
                .read_file(&path_text(path))
                .map_err(|error| error.to_string()),
        }
    }

    /// The headers and resources of the program file at `path` (its icons,
    /// manifest, version), read in parts, not the whole file (#1889:
    /// showing Firefox's installer in the launcher read all its 93 MB).
    pub fn read_resources(&self, path: &[String]) -> Option<Vec<u8>> {
        use crate::kernel::resources::resources_only;
        match self {
            Self::Host(_) => {
                use std::io::{Read, Seek, SeekFrom};
                let mut file = fs::File::open(self.host_path(path)?).ok()?;
                let size = file.metadata().ok()?.len();
                resources_only(size, &mut |offset, buffer| {
                    if file.seek(SeekFrom::Start(offset)).is_err() {
                        return 0;
                    }
                    let mut done = 0;
                    while done < buffer.len() {
                        match file.read(&mut buffer[done..]) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => done += n,
                        }
                    }
                    done
                })
            }
            Self::Image(fs) => {
                let entry = fs.entry(&path_text(path)).ok()?;
                resources_only(entry.size as u64, &mut |offset, buffer| fs.read_entry_at(&entry, offset, buffer).unwrap_or(0))
            }
        }
    }

    pub fn write(&self, path: &[String], bytes: &[u8]) -> Result<(), String> {
        let host = self.host_path_to_change(path).ok_or(READ_ONLY)?;
        if !crate::win32::crt::own_to_replace(&host) {
            return Err(READ_ONLY.into());
        }
        fs::write(host, bytes).map_err(|error| error.to_string())
    }

    pub fn create_dir(&self, path: &[String]) -> Result<(), String> {
        let host = self.host_path_to_change(path).ok_or(READ_ONLY)?;
        fs::create_dir_all(host).map_err(|error| error.to_string())
    }

    /// Rename in place. Changing only the case of a name is allowed.
    pub fn rename(&self, path: &[String], new_name: &str) -> Result<VolPath, String> {
        if Self::is_root(path) {
            return Err("A drive cannot be renamed here.".into());
        }
        let host = self.host_path_to_change(path).ok_or(READ_ONLY)?;
        let new_name = validate_name(new_name)?;
        let (old_name, parent) = path
            .split_last()
            .ok_or("The root folder cannot be renamed.")?;
        let target = join(parent, &new_name);
        if !old_name.eq_ignore_ascii_case(&new_name) && self.exists(&target) {
            return Err(format!(
                "Cannot rename {old_name}: A file with the name you specified already exists. Specify a different filename."
            ));
        }
        crate::win32::crt::move_host(&host, &host.with_file_name(&new_name)).map_err(|error| error.to_string())?;
        Ok(target)
    }

    /// Delete a file or a folder with everything in it.
    pub fn delete(&self, path: &[String]) -> Result<(), String> {
        if Self::is_root(path) {
            return Err("The root folder cannot be deleted.".into());
        }
        let host = self.host_path_to_change(path).ok_or(READ_ONLY)?;
        // (A link goes, not what it leads to: remove_dir_all follows none.)
        let result = if host.is_dir() {
            fs::remove_dir_all(&host)
        } else {
            fs::remove_file(&host)
        };
        result.map_err(|error| error.to_string())
    }

    /// Copy a file or folder tree to `target`.
    pub fn copy(&self, from: &[String], target: &[String]) -> Result<(), String> {
        let destination = self.host_path_to_change(target).ok_or(READ_ONLY)?;
        if target.len() > from.len()
            && target[..from.len()]
                .iter()
                .zip(from)
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
        {
            return Err("The destination folder is a subfolder of the source folder.".into());
        }
        copy_tree(&self.host_path(from).unwrap_or_default(), &destination)
            .map_err(|error| error.to_string())
    }

    /// Move a file or folder tree into another folder.
    pub fn move_to(&self, from: &[String], target: &[String]) -> Result<(), String> {
        let destination = self.host_path_to_change(target).ok_or(READ_ONLY)?;
        if target.len() > from.len()
            && target[..from.len()]
                .iter()
                .zip(from)
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
        {
            return Err("The destination folder is a subfolder of the source folder.".into());
        }
        // (Out of a drive that shows a host folder: copied out, #894.)
        crate::win32::crt::move_host(&self.host_path_to_change(from).unwrap_or_default(), &destination)
            .map_err(|error| error.to_string())
    }

    /// The first free name of the form `stem.ext`, `stem (2).ext`, ...
    pub fn unique_name(&self, dir: &[String], stem: &str, ext: &str) -> String {
        let names: Vec<String> = self
            .list(dir)
            .unwrap_or_default()
            .into_iter()
            .map(|e| e.name.to_ascii_lowercase())
            .collect();
        let make = |n: usize| {
            let base = if n == 1 {
                stem.to_string()
            } else {
                format!("{stem} ({n})")
            };
            if ext.is_empty() {
                base
            } else {
                format!("{base}.{ext}")
            }
        };
        (1..)
            .map(make)
            .find(|name| !names.contains(&name.to_ascii_lowercase()))
            .unwrap()
    }

    /// The name Windows gives a pasted copy: `Copy of X`, `Copy (2) of X`.
    pub fn copy_name(&self, dir: &[String], name: &str) -> String {
        if !self.exists(&join(dir, name)) {
            return name.to_string();
        }
        let names: Vec<String> = self
            .list(dir)
            .unwrap_or_default()
            .into_iter()
            .map(|e| e.name.to_ascii_lowercase())
            .collect();
        (1..)
            .map(|n: usize| {
                if n == 1 {
                    format!("Copy of {name}")
                } else {
                    format!("Copy ({n}) of {name}")
                }
            })
            .find(|candidate| !names.contains(&candidate.to_ascii_lowercase()))
            .unwrap()
    }
}

/// Copy `from` to `to`, a folder with all in it. Each target is the
/// drive's own before it is written (#952): a folder of a drive that only
/// shows a host folder, and a file there that is a link to the host's.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    crate::win32::crt::own_before_change(to, false);
    if from.is_dir() {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        if !crate::win32::crt::own_to_replace(to) {
            return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, READ_ONLY));
        }
        fs::copy(from, to).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn temp_volume(tag: &str) -> (Volume, PathBuf) {
        let root = crate::win32::crt::TestDir::new(&format!("volume-{tag}")).kept();
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        (Volume::Host(root.clone()), root)
    }

    /// The folder of #697: folders first, then names as Explorer sorts
    /// them, accents with their letters and numbers by value.
    #[test]
    fn a_folder_lists_as_explorer_sorts_it() {
        let (volume, root) = temp_volume("collate");
        for name in ["Żółw.txt", "zebra.txt", "ÉCOLE.doc", "egg.txt", "Straße.txt", "file2.txt", "file10.txt"] {
            fs::write(root.join(name), b"x").unwrap();
        }
        for name in ["Zdjęcia", "Archiwum 10", "Archiwum 9"] {
            fs::create_dir(root.join(name)).unwrap();
        }
        let names: Vec<String> = volume.list(&[]).unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(
            names,
            ["Archiwum 9", "Archiwum 10", "Zdjęcia", "ÉCOLE.doc", "egg.txt", "file2.txt", "file10.txt", "Straße.txt", "zebra.txt", "Żółw.txt"]
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn paths_parse_from_guest_and_shell_forms() {
        assert_eq!(
            parse_path("C:\\My Documents\\a.txt"),
            vec!["My Documents", "a.txt"]
        );
        assert_eq!(parse_path("\\WINDOWS\\..\\TEMP\\"), vec!["TEMP"]);
        assert_eq!(parse_path("\"C:\\\""), Vec::<String>::new());
        assert_eq!(path_text(&parse_path("A/B")), "\\A\\B");
    }

    #[test]
    fn drives_after_c_have_paths_of_their_own() {
        let (volume, root) = temp_volume("drives");
        let d = |rest: &[&str]| -> VolPath { std::iter::once("D:").chain(rest.iter().copied()).map(String::from).collect() };
        assert_eq!(volume.guest_path(&d(&["Docs", "a.txt"])), "D:\\Docs\\a.txt");
        assert_eq!(volume.guest_path(&d(&[])), "D:\\");
        assert_eq!(volume.guest_path(&parse_path("\\Docs")), "C:\\Docs");
        assert_eq!(volume.guest_path(&[COMPUTER.to_string()]), "My Computer");
        // Picked in My Computer: by its name there, or its letter.
        let computer = |name: &str| vec![COMPUTER.to_string(), name.to_string()];
        assert_eq!(Volume::normalize(computer("OTW NTFS (D:)")), d(&[]));
        assert_eq!(Volume::normalize(computer("e:")), vec!["E:".to_string()]);
        assert_eq!(Volume::normalize(computer("Local Disk (C:)")), Vec::<String>::new());
        let mut deeper = computer("Data (D:)");
        deeper.push("x".into());
        assert_eq!(Volume::normalize(deeper), d(&["x"]));
        assert_eq!(Volume::normalize(parse_path("\\A")), parse_path("\\A"));
        assert_eq!(drive_name(b'D', "  "), "Local Disk (D:)");
        // Roots are not renamed or deleted.
        assert!(Volume::is_root(&d(&[])) && Volume::is_root(&[]) && Volume::is_root(&[COMPUTER.to_string()]));
        assert!(!Volume::is_root(&d(&["x"])));
        assert!(volume.delete(&d(&[])).is_err());
        assert!(volume.rename(&d(&[]), "x").is_err());
        assert!(volume.entry(&d(&[])).unwrap().is_dir);
        // With only C:, My Computer is C:'s root; above a folder, its parent.
        if volume.drives().len() == 1 {
            assert_eq!(volume.computer(), Vec::<String>::new());
            assert_eq!(volume.parent(&[]), None);
        }
        assert_eq!(volume.parent(&parse_path("\\A\\B")), Some(parse_path("\\A")));
        assert_eq!(volume.name_in_parent(&parse_path("\\A\\B")), "B");
        assert_eq!(volume.name_in_parent(&[]), "Local Disk (C:)");
        assert_eq!(volume.list(&[COMPUTER.to_string()]).unwrap()[0].name, "Local Disk (C:)");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn names_are_validated_like_windows() {
        assert_eq!(validate_name("  Notes.txt. ").unwrap(), "Notes.txt");
        assert!(validate_name("a:b").is_err());
        assert!(validate_name("   ").is_err());
    }

    #[test]
    fn host_volume_creates_renames_copies_and_deletes() {
        let (volume, root) = temp_volume("ops");
        volume.create_dir(&parse_path("\\Docs")).unwrap();
        assert_eq!(volume.unique_name(&[], "New Folder", ""), "New Folder");
        volume.create_dir(&parse_path("\\New Folder")).unwrap();
        assert_eq!(volume.unique_name(&[], "New Folder", ""), "New Folder (2)");
        volume
            .write(&parse_path("\\docs\\a.txt"), b"hello")
            .unwrap();
        // Case-insensitive lookup finds the existing folder.
        assert_eq!(fs::read(root.join("Docs/a.txt")).unwrap(), b"hello");
        let renamed = volume
            .rename(&parse_path("\\Docs\\a.txt"), "b.txt")
            .unwrap();
        assert_eq!(renamed, parse_path("\\Docs\\b.txt"));
        volume.write(&parse_path("\\Docs\\c.txt"), b"").unwrap();
        assert!(volume
            .rename(&parse_path("\\Docs\\c.txt"), "B.TXT")
            .is_err());
        let copy = volume.copy_name(&parse_path("\\Docs"), "b.txt");
        assert_eq!(copy, "Copy of b.txt");
        volume
            .copy(
                &parse_path("\\Docs\\b.txt"),
                &join(&parse_path("\\Docs"), &copy),
            )
            .unwrap();
        assert!(volume
            .copy(&parse_path("\\Docs"), &parse_path("\\Docs\\Inner"))
            .is_err());
        let names: Vec<String> = volume
            .list(&parse_path("\\Docs"))
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["b.txt", "c.txt", "Copy of b.txt"]);
        volume.delete(&parse_path("\\Docs")).unwrap();
        let top: Vec<Entry> = volume.list(&[]).unwrap();
        assert_eq!(
            top,
            vec![Entry {
                name: "New Folder".into(),
                is_dir: true,
                size: 0
            }]
        );
        let _ = fs::remove_dir_all(root);
    }

    /// #952: on a drive that only shows a host folder (#894, a folder
    /// of links), what the shell writes, makes, renames, copies, moves and
    /// deletes changes the drive: the host folder keeps every byte and
    /// name.
    #[cfg(unix)]
    #[test]
    fn the_shell_changes_a_shown_drive_and_not_the_host_folder() {
        let (volume, _root) = temp_volume("shown-c");
        let host = crate::win32::crt::TestDir::new("volume-shown-host");
        let view = crate::win32::crt::TestDir::new("volume-shown-view");
        fs::create_dir_all(host.join("Sub/Deep")).unwrap();
        for (name, text) in [("a.txt", "host a"), ("Sub/b.txt", "host b"), ("Sub/c.txt", "host c"), ("Sub/Deep/d.txt", "host d")] {
            fs::write(host.join(name), text).unwrap();
        }
        let before = |p: &str| fs::read_to_string(host.join(p)).unwrap();
        crate::win32::crt::test_show_as_drive(b'D', &view, &host);
        let d = |text: &str| -> VolPath { std::iter::once("D:".to_string()).chain(parse_path(text)).collect() };
        // Written whole: a file a link showed, and a new one in a folder a
        // link showed.
        volume.write(&d(r"\a.txt"), b"mine").unwrap();
        volume.write(&d(r"\Sub\new.txt"), b"new").unwrap();
        assert_eq!(volume.read(&d(r"\a.txt")).unwrap(), b"mine");
        assert_eq!(volume.read(&d(r"\Sub\new.txt")).unwrap(), b"new");
        // Folders made, a file renamed, one deleted, in folders links show.
        volume.create_dir(&d(r"\Sub\Deep\Made")).unwrap();
        volume.rename(&d(r"\Sub\b.txt"), "renamed.txt").unwrap();
        volume.delete(&d(r"\Sub\c.txt")).unwrap();
        assert!(volume.exists(&d(r"\Sub\renamed.txt")) && !volume.exists(&d(r"\Sub\b.txt")) && !volume.exists(&d(r"\Sub\c.txt")));
        // Copied over a file a link shows, into a folder a link shows.
        volume.write(&parse_path(r"\x.txt"), b"from c").unwrap();
        volume.copy(&parse_path(r"\x.txt"), &d(r"\Sub\Deep\d.txt")).unwrap();
        assert_eq!(volume.read(&d(r"\Sub\Deep\d.txt")).unwrap(), b"from c");
        // A tree copied over the folder: each folder and file of it.
        fs::create_dir_all(_root.join("Tree/Deep")).unwrap();
        fs::write(_root.join("Tree/Deep/d.txt"), b"tree d").unwrap();
        volume.copy(&parse_path(r"\Tree"), &d(r"\Sub")).unwrap();
        assert_eq!(volume.read(&d(r"\Sub\Deep\d.txt")).unwrap(), b"tree d");
        // Moved in, and out (copied out: the host's file stays).
        volume.move_to(&parse_path(r"\x.txt"), &d(r"\moved.txt")).unwrap();
        volume.move_to(&d(r"\Sub\renamed.txt"), &parse_path(r"\out.txt")).unwrap();
        assert_eq!(volume.read(&parse_path(r"\out.txt")).unwrap(), b"host b");
        assert!(!volume.exists(&d(r"\Sub\renamed.txt")));
        // The whole folder deleted.
        volume.delete(&d(r"\Sub")).unwrap();
        assert!(!volume.exists(&d(r"\Sub")));
        // The host folder as it was.
        assert_eq!((before("a.txt"), before("Sub/b.txt"), before("Sub/c.txt"), before("Sub/Deep/d.txt")), ("host a".into(), "host b".into(), "host c".into(), "host d".into()));
        let mut names: Vec<String> = Vec::new();
        fn walk(dir: &Path, names: &mut Vec<String>, base: &Path) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                names.push(path.strip_prefix(base).unwrap().to_string_lossy().into_owned());
                if path.is_dir() {
                    walk(&path, names, base);
                }
            }
        }
        walk(&host, &mut names, &host);
        names.sort();
        assert_eq!(names, ["Sub", "Sub/Deep", "Sub/Deep/d.txt", "Sub/b.txt", "Sub/c.txt", "a.txt"]);
        crate::win32::crt::TEST_DRIVES.with(|d| d.borrow_mut().clear());
    }

    #[test]
    fn image_volume_is_read_only() {
        let Some(image) = crate::test_binary("disks/OTWDISK.IMG") else {
            return;
        };
        let fs = Fat32FileSystem::new(image).unwrap();
        let volume = Volume::Image(Rc::new(fs));
        assert!(volume
            .list(&[])
            .unwrap()
            .iter()
            .any(|e| e.name.eq_ignore_ascii_case("NOTEPAD.EXE")));
        assert!(volume.create_dir(&parse_path("\\X")).is_err());
        assert!(!volume.writable());
    }
}
