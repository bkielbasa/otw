//! The host's files: `std::fs`'s calls that change a folder, each telling
//! the folder watches (`fs_watch`, #1831) what it changed once it did, as
//! the bare-metal kernel's file layer (`bare::fs`) does. With no folder
//! watched they are `std`'s and nothing more.
//!
//! (A file a host `File` makes or writes is not told: on a host only the
//! calls by path are. The unit tests that need more tell the registry
//! themselves.)

use ::std::io;
use ::std::path::Path;

use crate::fs_watch;

fn text(path: &Path) -> ::std::borrow::Cow<'_, str> {
    path.to_string_lossy()
}

fn is_dir(path: &Path) -> bool {
    ::std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

pub fn write<P: AsRef<Path>, C: AsRef<[u8]>>(path: P, contents: C) -> io::Result<()> {
    let path = path.as_ref();
    if !fs_watch::any() {
        return ::std::fs::write(path, contents);
    }
    let existed = path.exists();
    ::std::fs::write(path, contents)?;
    if existed {
        fs_watch::modified(&text(path), fs_watch::SIZE | fs_watch::LAST_WRITE);
    } else {
        fs_watch::added(&text(path), false);
    }
    Ok(())
}

pub fn copy<P: AsRef<Path>, Q: AsRef<Path>>(from: P, to: Q) -> io::Result<u64> {
    let to = to.as_ref();
    let existed = fs_watch::any() && to.exists();
    let copied = ::std::fs::copy(from, to)?;
    if existed {
        fs_watch::modified(&text(to), fs_watch::SIZE | fs_watch::LAST_WRITE);
    } else {
        fs_watch::added(&text(to), false);
    }
    Ok(copied)
}

pub fn create_dir<P: AsRef<Path>>(path: P) -> io::Result<()> {
    let path = path.as_ref();
    ::std::fs::create_dir(path)?;
    fs_watch::added(&text(path), true);
    Ok(())
}

pub fn create_dir_all<P: AsRef<Path>>(path: P) -> io::Result<()> {
    let path = path.as_ref();
    if !fs_watch::any() {
        return ::std::fs::create_dir_all(path);
    }
    if path.as_os_str().is_empty() || path.is_dir() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        create_dir_all(parent)?;
    }
    match create_dir(path) {
        Err(_) if path.is_dir() => Ok(()),
        other => other,
    }
}

pub fn hard_link<P: AsRef<Path>, Q: AsRef<Path>>(original: P, link: Q) -> io::Result<()> {
    let link = link.as_ref();
    ::std::fs::hard_link(original, link)?;
    fs_watch::added(&text(link), false);
    Ok(())
}

pub fn remove_file<P: AsRef<Path>>(path: P) -> io::Result<()> {
    let path = path.as_ref();
    ::std::fs::remove_file(path)?;
    fs_watch::removed(&text(path), false);
    Ok(())
}

pub fn remove_dir<P: AsRef<Path>>(path: P) -> io::Result<()> {
    let path = path.as_ref();
    ::std::fs::remove_dir(path)?;
    fs_watch::removed(&text(path), true);
    Ok(())
}

pub fn remove_dir_all<P: AsRef<Path>>(path: P) -> io::Result<()> {
    let path = path.as_ref();
    if !fs_watch::any() || !is_dir(path) {
        return ::std::fs::remove_dir_all(path);
    }
    for entry in ::std::fs::read_dir(path)? {
        let child = entry?.path();
        if is_dir(&child) {
            remove_dir_all(&child)?;
        } else {
            remove_file(&child)?;
        }
    }
    remove_dir(path)
}

pub fn rename<P: AsRef<Path>, Q: AsRef<Path>>(from: P, to: Q) -> io::Result<()> {
    let (from, to) = (from.as_ref(), to.as_ref());
    let directory = fs_watch::any() && is_dir(from);
    let replaced = fs_watch::any() && fs_watch::key(&text(from)) != fs_watch::key(&text(to)) && to.exists();
    ::std::fs::rename(from, to)?;
    fs_watch::renamed(&text(from), &text(to), directory, replaced);
    Ok(())
}

pub fn set_permissions<P: AsRef<Path>>(path: P, permissions: ::std::fs::Permissions) -> io::Result<()> {
    let path = path.as_ref();
    ::std::fs::set_permissions(path, permissions)?;
    fs_watch::modified(&text(path), fs_watch::ATTRIBUTES);
    Ok(())
}
