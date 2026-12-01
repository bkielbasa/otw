//! An existing drive C: (Windows 95 style, no accounts) becomes the first
//! administrator's: their profile adopts what was the one desktop, the
//! documents and the application data, and the Start Menu becomes the
//! all-users one (installed programs are for everyone). Files are moved,
//! never overwritten: a name already taken keeps both (`name (2).ext`),
//! and only identical duplicates are dropped. The emptied folders stay, so
//! programs that name them still find them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::path::Path;

use super::profile::{Folders, COMMON_DESKTOP, COMMON_START_MENU};
use super::token::Token;
use crate::win32::crt;

/// What moves where: (Windows 95's folder, the profile's or the shared one).
pub fn legacy_moves(folders: &Folders) -> Vec<(&'static str, String)> {
    vec![
        ("C:\\WINDOWS\\Desktop", folders.desktop.clone()),
        ("C:\\My Documents", folders.documents.clone()),
        ("C:\\WINDOWS\\Application Data", folders.roaming.clone()),
        ("C:\\WINDOWS\\Favorites", folders.favorites.clone()),
        ("C:\\WINDOWS\\Start Menu", COMMON_START_MENU.to_string()),
    ]
}

/// `name`, or `stem (n).ext` with the first `n` from 2 not `taken`.
pub fn free_name(name: &str, taken: &dyn Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_string();
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, Some(ext)),
        _ => (name, None),
    };
    (2..)
        .map(|n| match ext {
            Some(ext) => format!("{stem} ({n}).{ext}"),
            None => format!("{stem} ({n})"),
        })
        .find(|candidate| !taken(candidate))
        .expect("a free name")
}

/// The entry of `dir` called `name`, whatever its case.
fn find(dir: &Path, name: &str) -> Option<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .map(|e| e.path())
}

fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, to)?;
    std::fs::remove_file(from)
}

/// Move everything in `from` into `to` (made if missing), merging folders
/// of the same name. Returns how many files moved.
pub fn merge_into(from: &Path, to: &Path) -> std::io::Result<usize> {
    std::fs::create_dir_all(to)?;
    let mut moved = 0;
    let entries: Vec<_> = std::fs::read_dir(from)?.filter_map(Result::ok).collect();
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let source = entry.path();
        let existing = find(to, &name);
        if source.is_dir() {
            match existing {
                Some(target) if target.is_dir() => {
                    moved += merge_into(&source, &target)?;
                    let _ = std::fs::remove_dir(&source);
                }
                _ => {
                    let free = free_name(&name, &|n| find(to, n).is_some());
                    let target = to.join(&free);
                    if std::fs::rename(&source, &target).is_err() {
                        moved += merge_into(&source, &target)?;
                        let _ = std::fs::remove_dir(&source);
                    } else {
                        moved += 1;
                    }
                }
            }
            continue;
        }
        match existing {
            Some(target) if target.is_file() && std::fs::read(&target).ok() == std::fs::read(&source).ok() => {
                // The same file is there already.
                std::fs::remove_file(&source)?;
            }
            Some(_) => {
                let free = free_name(&name, &|n| find(to, n).is_some());
                move_file(&source, &to.join(free))?;
                moved += 1;
            }
            None => {
                move_file(&source, &to.join(&name))?;
                moved += 1;
            }
        }
    }
    Ok(moved)
}

/// Remove the files of `from` that `shared` has too, by the same name and
/// with the same bytes: what every user sees already need not be anyone's
/// own copy. Returns how many went.
pub fn drop_shared_copies(from: &Path, shared: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(from) else {
        return 0;
    };
    let mut dropped = 0;
    for entry in entries.filter_map(Result::ok) {
        let source = entry.path();
        if !source.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let same = find(shared, &name).filter(|s| s.is_file()).is_some_and(|s| std::fs::read(&s).ok() == std::fs::read(&source).ok());
        if same && std::fs::remove_file(&source).is_ok() {
            dropped += 1;
        }
    }
    dropped
}

/// Give the first administrator what the drive had before it had users.
/// Returns what was moved, for the log.
pub fn adopt_legacy(token: &Token) -> Vec<String> {
    let mut notes = Vec::new();
    if token.is_legacy() {
        return notes;
    }
    for (from, to) in legacy_moves(&Folders::of(token)) {
        let (Some(from_host), Some(to_host)) = (crt::host_path(from.as_bytes()), crt::host_path(to.as_bytes())) else {
            continue;
        };
        if !from_host.is_dir() {
            continue;
        }
        // A shortcut the image put on both the old desktop and the public
        // one (the App Center's) would show twice on the new desktop.
        if from.eq_ignore_ascii_case("C:\\WINDOWS\\Desktop") {
            if let Some(public) = crt::host_path(COMMON_DESKTOP.as_bytes()) {
                drop_shared_copies(&from_host, &public);
            }
        }
        match merge_into(&from_host, &to_host) {
            Ok(0) => {}
            Ok(count) => notes.push(format!("moved {count} item(s) from {from} to {to}")),
            Err(error) => notes.push(format!("could not move everything from {from} to {to}: {error}")),
        }
    }
    notes
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn taken_names_get_a_number() {
        let taken = ["a.txt", "a (2).txt", "Folder"];
        let is_taken = |n: &str| taken.iter().any(|t| t.eq_ignore_ascii_case(n));
        assert_eq!(free_name("b.txt", &is_taken), "b.txt");
        assert_eq!(free_name("A.TXT", &is_taken), "A (3).TXT");
        assert_eq!(free_name("folder", &is_taken), "folder (2)");
        assert_eq!(free_name(".hidden", &|n| n == ".hidden"), ".hidden (2)");
    }

    #[test]
    fn merging_moves_everything_and_loses_nothing() {
        let root = std::env::temp_dir().join(format!("otw-migrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (from, to) = (root.join("old"), root.join("new"));
        std::fs::create_dir_all(from.join("Programs/Accessories")).unwrap();
        std::fs::create_dir_all(to.join("programs")).unwrap();
        std::fs::write(from.join("letter.txt"), b"mine").unwrap();
        std::fs::write(from.join("same.lnk"), b"link").unwrap();
        std::fs::write(from.join("Programs/Accessories/Notepad.lnk"), b"np").unwrap();
        std::fs::write(from.join("Programs/clash.txt"), b"old").unwrap();
        std::fs::write(to.join("same.lnk"), b"link").unwrap();
        std::fs::write(to.join("LETTER.TXT"), b"theirs").unwrap();
        std::fs::write(to.join("programs/clash.txt"), b"new").unwrap();

        let moved = merge_into(&from, &to).unwrap();
        assert_eq!(moved, 3);
        let read = |p: &str| std::fs::read(to.join(p)).unwrap();
        assert_eq!(read("LETTER.TXT"), b"theirs");
        assert_eq!(read("letter (2).txt"), b"mine");
        assert_eq!(read("same.lnk"), b"link");
        assert!(!to.join("same (2).lnk").exists(), "identical files are not doubled");
        assert_eq!(read("programs/Accessories/Notepad.lnk"), b"np");
        assert_eq!(read("programs/clash.txt"), b"new");
        assert_eq!(read("programs/clash (2).txt"), b"old");
        // The old folder is left, empty.
        assert!(from.is_dir());
        assert_eq!(std::fs::read_dir(&from).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn copies_of_shared_files_are_dropped_others_stay() {
        let root = std::env::temp_dir().join(format!("otw-migrate-shared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (old, public) = (root.join("old"), root.join("public"));
        std::fs::create_dir_all(old.join("App Center.lnk.d")).unwrap();
        std::fs::create_dir_all(&public).unwrap();
        // The image's App Center shortcut, on both desktops (issue #96).
        std::fs::write(old.join("App Center.lnk"), b"same link").unwrap();
        std::fs::write(public.join("app center.LNK"), b"same link").unwrap();
        // The same name with other bytes is the user's own: kept.
        std::fs::write(old.join("Notes.txt"), b"mine").unwrap();
        std::fs::write(public.join("Notes.txt"), b"everyone's").unwrap();
        std::fs::write(old.join("only-mine.txt"), b"x").unwrap();
        assert_eq!(drop_shared_copies(&old, &public), 1);
        assert!(!old.join("App Center.lnk").exists());
        assert!(old.join("Notes.txt").is_file() && old.join("only-mine.txt").is_file());
        assert!(old.join("App Center.lnk.d").is_dir(), "folders are left alone");
        assert!(public.join("app center.LNK").is_file());
        assert_eq!(drop_shared_copies(&root.join("missing"), &public), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_desktop_and_documents_go_to_the_profile_and_the_start_menu_is_shared() {
        let token = Token::user("Alice", crate::win32::security::Sid::new(5, &[21, 1, 2, 3, 1000]), true, "C:\\Users\\Alice", false);
        let moves = legacy_moves(&Folders::of(&token));
        let to = |from: &str| moves.iter().find(|(f, _)| *f == from).map(|(_, t)| t.as_str());
        assert_eq!(to("C:\\WINDOWS\\Desktop"), Some("C:\\Users\\Alice\\Desktop"));
        assert_eq!(to("C:\\My Documents"), Some("C:\\Users\\Alice\\Documents"));
        assert_eq!(to("C:\\WINDOWS\\Start Menu"), Some(COMMON_START_MENU));
        assert_eq!(to("C:\\WINDOWS\\Application Data"), Some("C:\\Users\\Alice\\AppData\\Roaming"));
        assert!(adopt_legacy(&Token::legacy()).is_empty());
    }
}
