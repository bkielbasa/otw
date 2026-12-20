//! The shell's side of a drag: what is where on the screen, the drops handed to the desktop and what the shell takes (#662).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── What is where on the screen ──────────────────────────────────────────

/// The shell's parts of the screen, for a drag: its windows in front of
/// the programs (the taskbar, the folder window in use, ...) and behind
/// them, the front one first, each with whether it takes a drop; under
/// everything the desktop, which does.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShellPlaces {
    pub over: Vec<(Rect, bool)>,
    pub under: Vec<(Rect, bool)>,
    pub desktop: bool,
}

/// The screen as the desktop last showed it: its programs' windows (back
/// to front, `published::View`) and the shell's places.
#[derive(Clone, Default)]
pub struct Screen {
    pub views: Vec<View>,
    pub shell: ShellPlaces,
}

/// What is under a point of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// Nothing that takes a drop (the taskbar, a dialog of the shell's).
    Nothing,
    /// A program's top-level window.
    Program { pid: u32, hwnd: u32 },
    /// The shell's folder window or the desktop.
    Shell,
}

/// What is at (x, y) on `screen`.
pub fn locate(screen: &Screen, x: i32, y: i32) -> Over {
    let shell = |(rect, takes): &(Rect, bool)| rect.contains(x, y).then_some(if *takes { Over::Shell } else { Over::Nothing });
    if let Some(over) = screen.shell.over.iter().find_map(shell) {
        return over;
    }
    if let Some((pid, hwnd)) = crate::win32::published::window_at(&screen.views, x, y) {
        return Over::Program { pid, hwnd };
    }
    if let Some(over) = screen.shell.under.iter().find_map(shell) {
        return over;
    }
    if screen.shell.desktop {
        Over::Shell
    } else {
        Over::Nothing
    }
}

static SCREEN: Mutex<Option<Screen>> = Mutex::new(None);
static SHELL_DROPS: Mutex<Vec<ShellDrop>> = Mutex::new(Vec::new());
/// The drops on the shell it is done with (their ids).
static SHELL_DONE: Mutex<Vec<u64>> = Mutex::new(Vec::new());
// Unit tests run in parallel: each thread its own.
#[cfg(any(test, feature = "testing"))]
thread_local! {
    static TEST_SCREEN: Mutex<Option<Screen>> = const { Mutex::new(None) };
    static TEST_SHELL_DROPS: Mutex<Vec<ShellDrop>> = const { Mutex::new(Vec::new()) };
    static TEST_SHELL_DONE: Mutex<Vec<u64>> = const { Mutex::new(Vec::new()) };
}

fn with_shell_done<T>(f: impl FnOnce(&mut Vec<u64>) -> T) -> T {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_SHELL_DONE.with(|s| f(&mut s.lock().unwrap_or_else(PoisonError::into_inner)));
    }
    f(&mut SHELL_DONE.lock().unwrap_or_else(PoisonError::into_inner))
}

/// The shell is done with drop `id`: its files are where they go (or it
/// was given up), so the source may let go of them.
pub fn shell_drop_done(id: u64) {
    with_shell_done(|done| {
        done.push(id);
        // (Answers nobody waits for any more do not pile up.)
        if done.len() > 64 {
            done.remove(0);
        }
    });
}

/// Whether the shell is done with drop `id` (the answer taken).
pub fn take_shell_done(id: u64) -> bool {
    with_shell_done(|done| match done.iter().position(|&d| d == id) {
        Some(index) => {
            done.remove(index);
            true
        }
        None => false,
    })
}

/// How long a program's drop on the shell waits for the shell to have
/// moved or copied what it dropped, in milliseconds: Explorer's Drop is
/// done when it returns, and sources count on it (Firefox deletes the
/// file it made for a picture once DoDragDrop returns; archivers delete
/// what they extracted for the drag).
pub(super) const SHELL_WAIT_MS: u64 = 60_000;

pub(super) fn with_screen<T>(f: impl FnOnce(&mut Option<Screen>) -> T) -> T {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_SCREEN.with(|s| f(&mut s.lock().unwrap_or_else(PoisonError::into_inner)));
    }
    f(&mut SCREEN.lock().unwrap_or_else(PoisonError::into_inner))
}

pub(super) fn with_shell_drops<T>(f: impl FnOnce(&mut Vec<ShellDrop>) -> T) -> T {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_SHELL_DROPS.with(|s| f(&mut s.lock().unwrap_or_else(PoisonError::into_inner)));
    }
    f(&mut SHELL_DROPS.lock().unwrap_or_else(PoisonError::into_inner))
}

/// The desktop's screen, for drags (each frame).
pub fn publish_screen(screen: Screen) {
    with_screen(|s| *s = Some(screen));
}

/// What is at (x, y), None without a desktop (the headless runner: only
/// the dragging program's own windows are there).
pub(super) fn over_at(x: i32, y: i32) -> Option<Over> {
    with_screen(|s| s.as_ref().map(|screen| locate(screen, x, y)))
}

/// A drop on the shell from a program's drag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellDrop {
    /// Which (the shell says when it is done with it, [`shell_drop_done`]).
    pub id: u64,
    /// Where, on the screen.
    pub at: (i32, i32),
    pub keys: u32,
    /// What the shell said it would do (DROPEFFECT_*).
    pub effect: u32,
    /// What the source offered.
    pub entries: Vec<(ClipFormat, Vec<u8>)>,
}

/// The drops on the shell since the desktop last looked.
pub fn take_shell_drops() -> Vec<ShellDrop> {
    with_shell_drops(std::mem::take)
}

/// The files a drag carries (its CF_HDROP; else its `Shell IDList Array`,
/// #663), as paths.
pub fn files_of(entries: &[(ClipFormat, Vec<u8>)]) -> Vec<String> {
    let find = |format: ClipFormat| entries.iter().find(|(f, _)| *f == format).map(|(_, bytes)| bytes);
    if let Some(bytes) = find(ClipFormat::Standard(CF_HDROP)) {
        return clipboard::dropped_files(bytes).0.iter().map(|name| String::from_utf16_lossy(name)).collect();
    }
    find(ClipFormat::Named(SHELL_IDLIST.into())).map(|bytes| crate::win32::shellfolder::cida_paths(bytes)).unwrap_or_default()
}

// ── What the shell takes (#662) ──────────────────────────────────────────

/// The shell's formats for files that are not on a disk (a picture or a
/// link dragged from a browser, a mail's attachment): the files' names
/// (FILEGROUPDESCRIPTORW, or the ANSI one) and each one's bytes.
pub const FILE_DESCRIPTOR_W: &str = "FileGroupDescriptorW";
pub const FILE_DESCRIPTOR_A: &str = "FileGroupDescriptor";
/// Each file's bytes: one entry per file of the descriptor, in its order
/// (a source answers GetData of it with FORMATETC.lindex the file's
/// index).
pub const FILE_CONTENTS: &str = "FileContents";

const FD_ATTRIBUTES: u32 = 0x04;
const FD_WRITESTIME: u32 = 0x20;
pub(super) const FD_FILESIZE: u32 = 0x40;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
/// FILEDESCRIPTORW's size (its name 260 UTF-16 units), FILEDESCRIPTORA's.
const DESCRIPTOR_W: usize = 592;
const DESCRIPTOR_A: usize = 332;

/// A file a FILEGROUPDESCRIPTOR names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Virtual {
    /// Its name, perhaps under folders of the drop (`folder\name.txt`).
    pub name: String,
    pub dir: bool,
    pub size: Option<u64>,
    /// Its last write (a FILETIME), when the source gave it.
    pub written: Option<u64>,
}

/// The files a drag's FileGroupDescriptorW (or FileGroupDescriptor)
/// names, in order; none without one.
pub fn virtual_files(entries: &[(ClipFormat, Vec<u8>)]) -> Vec<Virtual> {
    let named = |name: &str| entries.iter().find(|(f, _)| *f == ClipFormat::Named(name.into())).map(|(_, b)| b.as_slice());
    let (bytes, wide) = match (named(FILE_DESCRIPTOR_W), named(FILE_DESCRIPTOR_A)) {
        (Some(bytes), _) => (bytes, true),
        (None, Some(bytes)) => (bytes, false),
        (None, None) => return Vec::new(),
    };
    let word = |b: &[u8], at: usize| b.get(at..at + 4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).unwrap_or(0);
    let count = word(bytes, 0) as usize;
    let size = if wide { DESCRIPTOR_W } else { DESCRIPTOR_A };
    let mut files = Vec::new();
    for index in 0..count.min(4096) {
        let Some(d) = bytes.get(4 + index * size..4 + (index + 1) * size) else { break };
        let flags = word(d, 0);
        let attributes = word(d, 36);
        let written = u64::from(word(d, 56)) | u64::from(word(d, 60)) << 32;
        let size_value = u64::from(word(d, 64)) << 32 | u64::from(word(d, 68));
        let name = if wide {
            let units: Vec<u16> = d[72..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            String::from_utf16_lossy(&units)
        } else {
            let end = d[72..].iter().position(|&b| b == 0).unwrap_or(d.len() - 72);
            crate::win32::unicode::ansi_to_string(&d[72..72 + end])
        };
        if name.is_empty() {
            continue;
        }
        files.push(Virtual {
            name,
            dir: flags & FD_ATTRIBUTES != 0 && attributes & FILE_ATTRIBUTE_DIRECTORY != 0,
            size: (flags & FD_FILESIZE != 0).then_some(size_value),
            written: (flags & FD_WRITESTIME != 0).then_some(written),
        });
    }
    files
}

/// A FILEGROUPDESCRIPTORW naming `files` (with their sizes and folders),
/// as a source offers it.
pub fn file_group_descriptor(files: &[Virtual]) -> Vec<u8> {
    let mut out = (files.len() as u32).to_le_bytes().to_vec();
    for file in files {
        let mut d = vec![0u8; DESCRIPTOR_W];
        let mut flags = FD_ATTRIBUTES | 0x8000_0000; // FD_UNICODE
        if let Some(size) = file.size {
            flags |= FD_FILESIZE;
            d[64..68].copy_from_slice(&((size >> 32) as u32).to_le_bytes());
            d[68..72].copy_from_slice(&(size as u32).to_le_bytes());
        }
        if let Some(written) = file.written {
            flags |= FD_WRITESTIME;
            d[56..64].copy_from_slice(&written.to_le_bytes());
        }
        d[0..4].copy_from_slice(&flags.to_le_bytes());
        let attributes = if file.dir { FILE_ATTRIBUTE_DIRECTORY } else { 0x80 };
        d[36..40].copy_from_slice(&attributes.to_le_bytes());
        for (i, unit) in file.name.encode_utf16().take(259).enumerate() {
            d[72 + 2 * i..74 + 2 * i].copy_from_slice(&unit.to_le_bytes());
        }
        out.extend_from_slice(&d);
    }
    out
}

/// What a drop on the shell (the desktop, the folder window) makes of
/// what a drag carries, as Explorer takes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellTakes {
    /// Files on a disk (CF_HDROP): moved, copied or linked.
    Files(Vec<String>),
    /// Files only the source has (FileGroupDescriptorW + FileContents):
    /// written there.
    Virtual(Vec<Virtual>),
    /// A picture without a file (CF_DIBV5, CF_DIB or PNG): saved as one.
    Picture,
    /// Text (CF_UNICODETEXT or CF_TEXT): saved as a text file, as the
    /// shell's scraps were.
    Text(String),
    Nothing,
}

/// What a drag's formats are to the shell: files before files that are
/// not on a disk, before a picture, before text.
pub fn shell_takes(entries: &[(ClipFormat, Vec<u8>)]) -> ShellTakes {
    let files = files_of(entries);
    if !files.is_empty() {
        return ShellTakes::Files(files);
    }
    let virtual_files = virtual_files(entries);
    if !virtual_files.is_empty() {
        return ShellTakes::Virtual(virtual_files);
    }
    let has = |format: ClipFormat| entries.iter().any(|(f, b)| *f == format && !b.is_empty());
    if has(ClipFormat::Standard(clipboard::CF_DIBV5)) || has(ClipFormat::Standard(clipboard::CF_DIB)) || has(ClipFormat::Named("PNG".into())) {
        return ShellTakes::Picture;
    }
    let text = entries.iter().find_map(|(f, b)| match f {
        ClipFormat::Standard(clipboard::CF_UNICODETEXT) => {
            let units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            Some(String::from_utf16_lossy(&units))
        }
        _ => None,
    });
    let text = text.or_else(|| {
        entries.iter().find(|(f, _)| *f == ClipFormat::Standard(clipboard::CF_TEXT)).map(|(_, b)| {
            let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
            crate::win32::unicode::ansi_to_string(&b[..end])
        })
    });
    match text {
        Some(text) if !text.trim().is_empty() => ShellTakes::Text(text),
        _ => ShellTakes::Nothing,
    }
}

/// What a drop on the shell does: files move, copy or link as the keys
/// say ([`shell_effect`]); what is not on a disk is copied (the source
/// keeps it, as Explorer asks of it); nothing, when the shell takes none
/// of it.
pub fn shell_drop_effect(takes: &ShellTakes, keys: u32, allowed: u32) -> u32 {
    match takes {
        ShellTakes::Files(_) => shell_effect(keys, allowed),
        ShellTakes::Nothing => DROPEFFECT_NONE,
        _ => DROPEFFECT_COPY & allowed,
    }
}

/// The bytes of the files a drop's descriptor names, each its own
/// FileContents entry, in order (empty for a folder or one the source
/// did not give).
pub fn contents_of(entries: &[(ClipFormat, Vec<u8>)]) -> Vec<&[u8]> {
    entries.iter().filter(|(f, _)| *f == ClipFormat::Named(FILE_CONTENTS.into())).map(|(_, b)| b.as_slice()).collect()
}
