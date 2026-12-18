//! OLE drag and drop (#516, #517): `DoDragDrop`'s loop, the drop targets
//! `RegisterDragDrop` keeps, in the dragging program and in others, and
//! the shell's side of a drag.
//!
//! `DoDragDrop(data, source, allowed, &effect)` runs as ole32's does (Wine's
//! `OLEDD_TrackStateChange`, which ole32's tests pin): on each mouse or key
//! event the source is asked `QueryContinueDrag(escape pressed, key state)`;
//! when the window under the pointer changed the old target hears
//! `DragLeave` and the new one `DragEnter`; while the drag goes on the
//! target hears `DragOver` and the source `GiveFeedback(effect)` (its
//! `DRAGDROP_S_USEDEFAULTCURSORS` shows OLE's move, copy, link or no-drop
//! pointer); when it ends with a drop the target hears `Drop` if it would
//! take it (`DragLeave` if not), and the effect it chose comes back.
//!
//! A drop target is the one registered for the window under the pointer
//! or the nearest window it is inside. A window that only takes files the
//! old way (`DragAcceptFiles`) takes a drag that carries `CF_HDROP` as a
//! copy, and gets WM_DROPFILES on the drop, as Windows gives it.
//!
//! The pointer can be over another program's window: which one the
//! desktop says ([`publish_screen`]: its programs' windows, front to back,
//! and the shell's). That program's thread that owns the window runs its
//! target, as Windows runs it in the target's apartment: the dragging
//! program sends it the drag ([`DRAG_ENTER`] ... [`DRAG_DROP`], private
//! messages between processes, `xmsg`) and waits for the effect, and the
//! target is given a data object holding a copy of what the source
//! offers, taken when the drag first leaves its program (cross-process
//! COM would call back into the source; the copy answers the same). The
//! files a drag offers that are not on a disk are not copied: each one's
//! FileContents is asked of the source when the target wants it
//! (`Asks`, #680), during DragOver or at the Drop, as on Windows.
//!
//! The image a source gives the drag image helper (CLSID_DragDropHelper's
//! IDragSourceHelper, #666) goes along under the pointer while the drag
//! goes on, over every window: the desktop draws it with the pointer.
//!
//! Over the shell (its folder window, the desktop) the shell is the
//! target: it takes files (`CF_HDROP`) as Explorer does, moving them by
//! default, copying with Ctrl, linking with Ctrl+Shift or Alt
//! ([`shell_effect`]); the drop is handed to the desktop
//! ([`take_shell_drops`]). Files that are not on a disk
//! (`FileGroupDescriptorW` with each one's `FileContents`), a picture and
//! text are taken too ([`shell_takes`], #662): the shell saves them as
//! files.
//!
//! A drag the shell starts (files from its folder window) is told to the
//! program under the pointer as ole32 tells it ([`Outgoing`], #665):
//! DragEnter, DragOver as the pointer moves and while it rests, DragLeave
//! and Drop, its target's answer the pointer's shape; a drop on a program
//! the drag had not reached is [`DROP_FILES`] (all at once). While the
//! pointer rests, a program's own drag goes on every [`DRAG_TICK_US`].

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::{Mutex, PoisonError};

use crate::win32::clipboard::{self, com_call, ClipFormat, OleLayout, CF_HDROP};
use crate::win32::cursor::Shape;
use crate::win32::gfx::Rect;
use crate::win32::published::View;
use crate::win32::{ApiContext, GuestMemory, RawInput};

pub const DROPEFFECT_NONE: u32 = 0;
pub const DROPEFFECT_COPY: u32 = 1;
pub const DROPEFFECT_MOVE: u32 = 2;
pub const DROPEFFECT_LINK: u32 = 4;

pub const DRAGDROP_S_DROP: u32 = 0x0004_0100;
pub const DRAGDROP_S_CANCEL: u32 = 0x0004_0101;
pub const DRAGDROP_S_USEDEFAULTCURSORS: u32 = 0x0004_0102;

pub const MK_LBUTTON: u32 = 0x01;
pub const MK_RBUTTON: u32 = 0x02;
pub const MK_SHIFT: u32 = 0x04;
pub const MK_CONTROL: u32 = 0x08;
pub const MK_MBUTTON: u32 = 0x10;
pub const MK_ALT: u32 = 0x20;

const S_OK: u32 = 0;
const E_INVALIDARG: u32 = 0x8007_0057;
const E_OUTOFMEMORY: u32 = 0x8007_000E;
const E_NOINTERFACE: u32 = 0x8000_4002;
const DV_E_FORMATETC: u32 = 0x8004_0064;
const DV_E_TYMED: u32 = 0x8004_0069;
const OLE_E_ADVISENOTSUPPORTED: u32 = 0x8004_0003;
const DATA_S_SAMEFORMATETC: u32 = 0x0004_0130;
const TYMED_HGLOBAL: u32 = 1;

/// The private messages a drag sends the program whose window is under
/// the pointer: `wparam` the length of a [`Payload`], `lparam` where it
/// was copied. Above every window message number (never a program's).
pub const DRAG_ENTER: u32 = 0x0001_DD01;
pub const DRAG_OVER: u32 = 0x0001_DD02;
pub const DRAG_LEAVE: u32 = 0x0001_DD03;
pub const DRAG_DROP: u32 = 0x0001_DD04;
/// Files the shell's folder window dropped on the window (not waited
/// for): its target hears DragEnter, DragOver and Drop at once, or it gets
/// WM_DROPFILES.
pub const DROP_FILES: u32 = 0x0001_DD05;

/// The answer of a program none of whose windows there takes drops.
pub const NO_TARGET: u32 = u32::MAX;

/// How often a drag goes on while the pointer rests, in microseconds:
/// ole32's drag loop has a timer of 50 ms (Wine's DRAG_TIMER_DELAY), and
/// each tick is a step as a move is (QueryContinueDrag, DragOver,
/// GiveFeedback), so a target can scroll while the pointer is held at
/// its edge (#665).
pub const DRAG_TICK_US: u64 = 50_000;

/// How long a drag waits for another program's target, in milliseconds:
/// a target that does not answer is no target.
const REMOTE_WAIT_MS: u64 = 2000;

/// Whether `message` is one of a drag's between processes.
pub fn is_drag_message(message: u32) -> bool {
    (DRAG_ENTER..=DROP_FILES).contains(&message)
}

/// The MK_* key state of a drag (`grfKeyState`): the mouse buttons and
/// Shift, Ctrl and Alt held, from the virtual key states.
pub fn key_state(keys: &[u8]) -> u32 {
    let down = |vk: usize| keys.get(vk).is_some_and(|k| k & 0x80 != 0);
    [(0x10, MK_SHIFT), (0x11, MK_CONTROL), (0x12, MK_ALT), (0x01, MK_LBUTTON), (0x02, MK_RBUTTON), (0x04, MK_MBUTTON)]
        .into_iter()
        .filter(|&(vk, _)| down(vk))
        .fold(0, |state, (_, mk)| state | mk)
}

/// OLE's default pointer for an effect (a source's GiveFeedback that
/// answers DRAGDROP_S_USEDEFAULTCURSORS): move before copy before link,
/// as ole32 picks; no effect, the no-drop pointer.
pub fn cursor_for(effect: u32) -> Shape {
    if effect & DROPEFFECT_MOVE != 0 {
        Shape::DragMove
    } else if effect & DROPEFFECT_COPY != 0 {
        Shape::DragCopy
    } else if effect & DROPEFFECT_LINK != 0 {
        Shape::DragLink
    } else {
        Shape::No
    }
}

/// What the shell does with files dropped on it, as Explorer decides for
/// a drop on the same drive: Ctrl+Shift or Alt links, Ctrl copies, Shift
/// moves; with none of them, a move (a copy, then a link, if the source
/// does not allow moving). A key the source does not allow: nothing.
pub fn shell_effect(keys: u32, allowed: u32) -> u32 {
    let wanted = if keys & (MK_CONTROL | MK_SHIFT) == MK_CONTROL | MK_SHIFT || keys & MK_ALT != 0 {
        DROPEFFECT_LINK
    } else if keys & MK_CONTROL != 0 {
        DROPEFFECT_COPY
    } else if keys & MK_SHIFT != 0 {
        DROPEFFECT_MOVE
    } else {
        return [DROPEFFECT_MOVE, DROPEFFECT_COPY, DROPEFFECT_LINK].into_iter().find(|e| allowed & e != 0).unwrap_or(DROPEFFECT_NONE);
    };
    wanted & allowed
}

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
const SHELL_WAIT_MS: u64 = 60_000;

fn with_screen<T>(f: impl FnOnce(&mut Option<Screen>) -> T) -> T {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_SCREEN.with(|s| f(&mut s.lock().unwrap_or_else(PoisonError::into_inner)));
    }
    f(&mut SCREEN.lock().unwrap_or_else(PoisonError::into_inner))
}

fn with_shell_drops<T>(f: impl FnOnce(&mut Vec<ShellDrop>) -> T) -> T {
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
fn over_at(x: i32, y: i32) -> Option<Over> {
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
const FD_FILESIZE: u32 = 0x40;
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

const TYMED_ISTREAM: u32 = 4;

// ── Drop descriptions and default drag images (#710) ─────────────────────

/// CFSTR_DROPDESCRIPTION: what a target says the drop would do.
pub const DROP_DESCRIPTION: &str = "DropDescription";

/// A DROPDESCRIPTION { DROPIMAGETYPE type; WCHAR szMessage[MAX_PATH];
/// WCHAR szInsert[MAX_PATH] }: "Copy to %1", %1 the insert.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropDescription {
    pub kind: i32,
    pub message: String,
    pub insert: String,
}

impl DropDescription {
    pub fn parse(bytes: &[u8]) -> Option<DropDescription> {
        let kind = i32::from_le_bytes(bytes.get(..4)?.try_into().ok()?);
        let text = |at: usize| {
            let units: Vec<u16> = bytes.get(at..).unwrap_or_default().chunks_exact(2).take(260).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            String::from_utf16_lossy(&units)
        };
        Some(DropDescription { kind, message: text(4), insert: text(4 + 520) })
    }

    /// Whether it shows anything: DROPIMAGE_INVALID asks for none (the
    /// pointer alone), as does no text.
    pub fn shows(&self) -> bool {
        self.kind != crate::win32::cursor::DROPIMAGE_INVALID && !self.message.is_empty()
    }

    /// Its text in parts, `%1` replaced by the insert (the parts that are
    /// it marked).
    pub fn parts(&self) -> Vec<(String, bool)> {
        let mut parts = Vec::new();
        let mut rest = self.message.as_str();
        while let Some(at) = rest.find("%1") {
            if at > 0 {
                parts.push((rest[..at].to_string(), false));
            }
            parts.push((self.insert.clone(), true));
            rest = &rest[at + 2..];
        }
        if !rest.is_empty() {
            parts.push((rest.to_string(), false));
        }
        parts.retain(|p| !p.0.is_empty());
        parts
    }

    /// The drag image `base` with it under the pointer.
    pub fn image(&self, base: Option<&crate::win32::cursor::PointerImage>) -> crate::win32::cursor::PointerImage {
        crate::win32::cursor::PointerImage::described(base, self.kind, &self.parts())
    }
}

/// The shell's drop description over the desktop for `effect`, as
/// Explorer's desktop gives one.
pub fn shell_description(effect: u32) -> Option<DropDescription> {
    use crate::win32::cursor::{DROPIMAGE_COPY, DROPIMAGE_LINK, DROPIMAGE_MOVE};
    let (kind, message) = if effect & DROPEFFECT_MOVE != 0 {
        (DROPIMAGE_MOVE, "Move to %1")
    } else if effect & DROPEFFECT_COPY != 0 {
        (DROPIMAGE_COPY, "Copy to %1")
    } else if effect & DROPEFFECT_LINK != 0 {
        (DROPIMAGE_LINK, "Create link in %1")
    } else {
        return None;
    };
    Some(DropDescription { kind, message: message.into(), insert: "Desktop".into() })
}

/// The image Windows' drag image helper makes of what is dragged when
/// it is given none (#710): a page for each of up to three files (any
/// data: one), stacked, with their number on the top one when there are
/// more. None when nothing is offered.
pub fn default_image(entries: &[(ClipFormat, Vec<u8>)]) -> Option<crate::win32::cursor::PointerImage> {
    if entries.is_empty() {
        return None;
    }
    let count = files_of(entries).len().max(virtual_files(entries).len()).max(1);
    // A page: white, a grey edge, its top right corner folded, lines of text.
    const SIDE: i32 = 32;
    let page = |x: i32, y: i32| -> u32 {
        const EDGE: u32 = 0xFF70_7070;
        let (left, right, top, bottom, fold) = (4, 27, 1, 30, 8);
        if x < left || x > right || y < top || y > bottom {
            return 0;
        }
        // The folded corner: cut off above its diagonal, the flap below it.
        let (dx, dy) = (x - (right - fold), y - top);
        if dx >= 0 && dy <= fold {
            return match dx.cmp(&dy) {
                core::cmp::Ordering::Greater => 0,
                core::cmp::Ordering::Equal => EDGE,
                core::cmp::Ordering::Less if dx == 0 || dy == fold => EDGE,
                core::cmp::Ordering::Less => 0xFFD8_D8D8,
            };
        }
        if x == left || x == right || y == top || y == bottom {
            return EDGE;
        }
        if (8..=23).contains(&x) && (12..=26).contains(&y) && y % 4 == 0 {
            return 0xFFA0_B4C8;
        }
        0xFFFF_FFFF
    };
    let shown = count.min(3) as i32;
    let (width, height) = (SIDE + 3 * (shown - 1), SIDE + 3 * (shown - 1));
    let mut pixels = vec![0u32; (width * height) as usize];
    // Back to front: each page 3 pixels up and to the left of the one behind.
    for index in (0..shown).rev() {
        let (ox, oy) = (3 * index, 3 * (shown - 1 - index));
        let (ox, oy) = (width - SIDE - ox, oy);
        for y in 0..SIDE {
            for x in 0..SIDE {
                let pixel = page(x, y);
                if pixel != 0 {
                    pixels[((oy + y) * width + ox + x) as usize] = pixel;
                }
            }
        }
    }
    if count > 1 {
        // The number, white on blue, at the front page's bottom right.
        let face = crate::win32::gfx::pick_face(13, true);
        let text = count.to_string().into_bytes();
        let text_width: i32 = text.iter().map(|&b| face.advance(b)).sum();
        let (bw, bh) = (text_width + 6, face.height + 2);
        let (bx, by) = (width - bw, height - bh);
        for y in 0..bh {
            for x in 0..bw {
                pixels[((by + y) * width + bx + x) as usize] = 0xFF2F_7ED8;
            }
        }
        let mut pen = bx + 3;
        for &byte in &text {
            for gy in 0..face.height {
                for gx in 0..face.advance(byte) {
                    if face.pixel(byte, gx, gy) {
                        pixels[((by + 1 + gy) * width + pen + gx) as usize] = 0xFFFF_FFFF;
                    }
                }
            }
            pen += face.advance(byte);
        }
    }
    // The pointer at the middle of the front page, as Windows holds a
    // default image.
    Some(crate::win32::cursor::PointerImage { width, height, hot: (width - SIDE + SIDE / 2, SIDE / 2), pixels })
}

/// The bytes of `format` a data object of this process gives in global
/// memory (GetData), if it does.
fn object_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: u32, format: &str) -> Option<Vec<u8>> {
    let layout = OleLayout::of(memory);
    let cf = clipboard::id_of(ctx, &ClipFormat::Named(format.into()));
    let scratch = ctx.shared.borrow_mut().heap.alloc(64)?;
    let (formatetc, medium) = (scratch, scratch + 32);
    let _ = memory.write_bytes(formatetc, &layout.formatetc(cf, TYMED_HGLOBAL));
    layout.write_medium(memory, medium, 0, 0);
    let mut out = None;
    if com_call(memory, data, 3, &[formatetc, medium]) == Some(S_OK) {
        let (tymed, handle, _) = layout.read_medium(memory, medium);
        if tymed == TYMED_HGLOBAL {
            out = clipboard::global_bytes(ctx, memory, handle);
        }
        clipboard::release_medium(ctx, memory, medium);
    }
    ctx.shared.borrow_mut().heap.free(scratch);
    out
}


/// FORMATETC.lindex of the FORMATETC at `at`.
fn read_lindex(layout: OleLayout, memory: &mut dyn GuestMemory, at: u32) -> i32 {
    memory.read_u32(at + if layout.x64 { 20 } else { 12 }).unwrap_or(u32::MAX) as i32
}

/// The bytes of file `index` of a data object of this process
/// (GetData of FileContents with that lindex, in global memory or a
/// stream), at most `limit` of them.
fn object_file_contents(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: u32, index: u32, limit: Option<u64>) -> Option<Vec<u8>> {
    const CHUNK: u32 = 0x10000;
    const MOST: usize = 512 << 20;
    let layout = OleLayout::of(memory);
    let cf = clipboard::id_of(ctx, &ClipFormat::Named(FILE_CONTENTS.into()));
    let scratch = ctx.shared.borrow_mut().heap.alloc(64 + 8 + CHUNK)?;
    let (format, medium, got, buffer) = (scratch, scratch + 32, scratch + 64, scratch + 72);
    let mut bytes = layout.formatetc(cf, TYMED_HGLOBAL | TYMED_ISTREAM);
    let at = if layout.x64 { 20 } else { 12 };
    bytes[at..at + 4].copy_from_slice(&index.to_le_bytes());
    let _ = memory.write_bytes(format, &bytes);
    layout.write_medium(memory, medium, 0, 0);
    let mut out = None;
    let hr = com_call(memory, data, 3, &[format, medium]);
    if trace() {
        let (tymed, handle, _) = layout.read_medium(memory, medium);
        eprintln!("[dragdrop] GetData(FileContents, lindex {index}): {hr:x?}, tymed {tymed} handle {handle:#x}");
    }
    if hr == Some(S_OK) {
        let (tymed, handle, release) = layout.read_medium(memory, medium);
        match tymed {
            TYMED_HGLOBAL => out = clipboard::global_bytes(ctx, memory, handle),
            TYMED_ISTREAM if handle != 0 => {
                // IStream::Read until it gives no more.
                let mut read = Vec::new();
                loop {
                    let _ = memory.write_u32(got, 0);
                    let hr = com_call(memory, handle, 3, &[buffer, CHUNK, got]).unwrap_or(E_INVALIDARG);
                    let n = memory.read_u32(got).unwrap_or(0).min(CHUNK);
                    if n > 0 {
                        read.extend_from_slice(&memory.read_bytes(buffer, n as usize).unwrap_or_default());
                    }
                    if hr & 0x8000_0000 != 0 || n == 0 || read.len() >= MOST || memory.stopping() {
                        if trace() {
                            eprintln!("[dragdrop] the stream gave {} bytes, its last Read {hr:#x}", read.len());
                        }
                        break;
                    }
                }
                out = Some(read);
            }
            _ => {}
        }
        // ReleaseStgMedium: the stream let go of too.
        if release == 0 && tymed == TYMED_ISTREAM && handle != 0 {
            com_call(memory, handle, 2, &[]);
            layout.write_medium(memory, medium, 0, 0);
        }
        clipboard::release_medium(ctx, memory, medium);
    }
    ctx.shared.borrow_mut().heap.free(scratch);
    if let (Some(bytes), Some(limit)) = (out.as_mut(), limit) {
        bytes.truncate(limit.min(usize::MAX as u64) as usize);
    }
    out
}

/// What the source offers with each of its virtual files' bytes
/// (FileContents) added, for a drop that saves them.
fn with_contents(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: u32, mut entries: Vec<(ClipFormat, Vec<u8>)>) -> Vec<(ClipFormat, Vec<u8>)> {
    // Files on a disk are what the shell takes first: their contents are
    // not asked for (Firefox's picture comes both ways).
    if !matches!(shell_takes(&entries), ShellTakes::Virtual(_)) {
        return entries;
    }
    let files = virtual_files(&entries);
    // (What the copy took of FileContents without an index is no file's.)
    entries.retain(|(f, _)| *f != ClipFormat::Named(FILE_CONTENTS.into()));
    for (index, file) in files.iter().enumerate() {
        let bytes = if file.dir { None } else { object_file_contents(ctx, memory, data, index as u32, file.size) };
        if trace() {
            eprintln!("[dragdrop] FileContents {index} ({}): {:?} bytes", file.name, bytes.as_ref().map(Vec::len));
        }
        entries.push((ClipFormat::Named(FILE_CONTENTS.into()), bytes.unwrap_or_default()));
    }
    entries
}

// ── Between processes ────────────────────────────────────────────────────

/// What a drag message carries: the drag, where the pointer is (screen),
/// the key state, the effects the source allows, and (DragEnter, the
/// shell's drop of files) what the source offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Payload {
    pub session: u64,
    pub at: (i32, i32),
    pub keys: u32,
    pub allowed: u32,
    pub entries: Vec<(ClipFormat, Vec<u8>)>,
}

impl Payload {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&self.session.to_le_bytes());
        for value in [self.at.0 as u32, self.at.1 as u32, self.keys, self.allowed, self.entries.len() as u32] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        for (format, bytes) in &self.entries {
            match format {
                ClipFormat::Standard(cf) => {
                    out.push(0);
                    out.extend_from_slice(&cf.to_le_bytes());
                }
                ClipFormat::Named(name) => {
                    out.push(1);
                    out.extend_from_slice(&(name.len() as u32).to_le_bytes());
                    out.extend_from_slice(name.as_bytes());
                }
            }
            out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(bytes);
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Payload> {
        let mut at = 0usize;
        let mut take = |len: usize| -> Option<&[u8]> {
            let slice = bytes.get(at..at.checked_add(len)?)?;
            at += len;
            Some(slice)
        };
        let session = u64::from_le_bytes(take(8)?.try_into().ok()?);
        let mut word = || -> Option<u32> { Some(u32::from_le_bytes(take(4)?.try_into().ok()?)) };
        let (x, y, keys, allowed, count) = (word()?, word()?, word()?, word()?, word()?);
        drop(word);
        let mut entries = Vec::new();
        for _ in 0..count.min(256) {
            let kind = take(1)?[0];
            let format = if kind == 0 {
                ClipFormat::Standard(u32::from_le_bytes(take(4)?.try_into().ok()?))
            } else {
                let len = u32::from_le_bytes(take(4)?.try_into().ok()?) as usize;
                ClipFormat::Named(String::from_utf8_lossy(take(len)?).into_owned())
            };
            let len = u32::from_le_bytes(take(4)?.try_into().ok()?) as usize;
            entries.push((format, take(len)?.to_vec()));
        }
        Some(Payload { session, at: (x as i32, y as i32), keys, allowed, entries })
    }
}

/// How the shell's drag reaches programs: a message to a program's
/// window (waited for, or not), the answer once it came, whether the
/// program still answers, and giving up on one.
pub trait Wire {
    fn send(&mut self, pid: u32, hwnd: u32, message: u32, payload: &Payload, answered: bool) -> u64;
    fn answer(&mut self, id: u64) -> Option<u32>;
    fn alive(&mut self, pid: u32) -> bool;
    fn abandon(&mut self, pid: u32, id: u64);
}

/// The wire between processes (`xmsg`), from the desktop: it sends and
/// looks for the answer the next time, never waits.
pub struct Xmsg;

impl Wire for Xmsg {
    fn send(&mut self, pid: u32, hwnd: u32, message: u32, payload: &Payload, answered: bool) -> u64 {
        use crate::win32::xmsg::{deliver_to, Kind, Message};
        let bytes = payload.encode();
        let kind = if answered { Kind::Sent } else { Kind::Notify };
        deliver_to(pid, Message { id: 0, high: (0, 0), from: 0, thread: 0, hwnd, message, wparam: bytes.len() as u32, lparam: 1, wide: true, kind, data: Some(bytes) })
    }
    fn answer(&mut self, id: u64) -> Option<u32> {
        crate::win32::xmsg::take_answer(id).map(|reply| reply.result)
    }
    fn alive(&mut self, pid: u32) -> bool {
        crate::win32::kobj::with(|k| k.answers(pid))
    }
    fn abandon(&mut self, pid: u32, id: u64) {
        crate::win32::xmsg::abandon(pid, id);
    }
}

/// The shell's drag of files over programs' windows (#665): as ole32's
/// loop does for a program's drag, the program under the pointer hears
/// DragEnter, DragOver as the pointer moves (and every [`DRAG_TICK_US`]
/// while it rests), DragLeave when it goes, and Drop; what its target
/// answers is the effect the pointer shows. The desktop cannot wait for
/// a program: each message's answer is looked for at the next step, and
/// while one is awaited no other is sent (the moves meanwhile are told
/// with the next).
pub struct Outgoing {
    session: u64,
    entries: Vec<(ClipFormat, Vec<u8>)>,
    allowed: u32,
    /// The program's top-level window under the pointer: (pid, hwnd).
    target: Option<(u32, u32)>,
    /// The message awaiting its answer: its id, and whether it was the
    /// DragEnter.
    waiting: Option<(u64, bool)>,
    /// What the target said it would do; None until it answered.
    effect: Option<u32>,
    /// The pointer and keys last told, and when (microseconds).
    told: ((i32, i32), u32),
    sent_at: u64,
}

impl Outgoing {
    pub fn new(entries: Vec<(ClipFormat, Vec<u8>)>, allowed: u32) -> Self {
        Outgoing { session: SESSIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed), entries, allowed, target: None, waiting: None, effect: None, told: ((0, 0), 0), sent_at: 0 }
    }

    /// What the target under the pointer would do: None while there is
    /// none, or it has not said yet.
    pub fn effect(&self) -> Option<u32> {
        self.target.and(self.effect)
    }

    pub fn target(&self) -> Option<(u32, u32)> {
        self.target
    }

    fn payload(&self, at: (i32, i32), keys: u32, entries: Vec<(ClipFormat, Vec<u8>)>) -> Payload {
        Payload { session: self.session, at, keys, allowed: self.allowed, entries }
    }

    fn send(&mut self, wire: &mut dyn Wire, message: u32, at: (i32, i32), keys: u32, now_us: u64) {
        let Some((pid, hwnd)) = self.target else { return };
        let entries = if message == DRAG_ENTER { self.entries.clone() } else { Vec::new() };
        let id = wire.send(pid, hwnd, message, &self.payload(at, keys, entries), true);
        self.waiting = Some((id, message == DRAG_ENTER));
        self.told = (at, keys);
        self.sent_at = now_us;
    }

    /// The pointer at `at` with the key state `keys`, over the program
    /// window `target` (or none), at `now_us`: the answer looked for,
    /// then what the target is to hear. Whether the effect changed.
    pub fn step(&mut self, wire: &mut dyn Wire, at: (i32, i32), keys: u32, target: Option<(u32, u32)>, now_us: u64) -> bool {
        let before = self.effect();
        if let (Some((id, _)), Some((pid, _))) = (self.waiting, self.target) {
            if let Some(answer) = wire.answer(id) {
                self.waiting = None;
                self.effect = Some(if answer == NO_TARGET { DROPEFFECT_NONE } else { answer & self.allowed });
            } else if !wire.alive(pid) || now_us.saturating_sub(self.sent_at) >= REMOTE_WAIT_MS * 1000 {
                // A program that does not answer takes nothing.
                wire.abandon(pid, id);
                self.waiting = None;
                self.effect = Some(DROPEFFECT_NONE);
            }
        }
        if target != self.target {
            self.leave(wire, at, keys);
            self.target = target;
            if target.is_some() {
                self.send(wire, DRAG_ENTER, at, keys, now_us);
            }
        } else if self.target.is_some() && self.waiting.is_none() && ((at, keys) != self.told || now_us.saturating_sub(self.sent_at) >= DRAG_TICK_US) {
            self.send(wire, DRAG_OVER, at, keys, now_us);
        }
        self.effect() != before
    }

    /// The pointer left the target (or the drag was given up): it hears
    /// DragLeave.
    pub fn leave(&mut self, wire: &mut dyn Wire, at: (i32, i32), keys: u32) {
        if let Some((pid, hwnd)) = self.target.take() {
            // (A message not delivered yet is taken back; one being
            // answered, its answer dropped.)
            if let Some((id, _)) = self.waiting.take() {
                wire.abandon(pid, id);
            }
            wire.send(pid, hwnd, DRAG_LEAVE, &self.payload(at, keys, Vec::new()), false);
        }
        self.effect = None;
    }

    /// The button came up at `at`: the target, unless it said it takes
    /// nothing, hears Drop. Whether it was dropped on.
    pub fn drop(mut self, wire: &mut dyn Wire, at: (i32, i32), keys: u32) -> bool {
        let Some((pid, hwnd)) = self.target else { return false };
        if self.effect == Some(DROPEFFECT_NONE) && self.waiting.is_none() {
            self.leave(wire, at, keys);
            return false;
        }
        match self.waiting.take() {
            // Its DragEnter not answered yet: entered, over and dropped
            // at once, as the shell's drop of files is.
            Some((id, true)) => {
                wire.abandon(pid, id);
                let entries = std::mem::take(&mut self.entries);
                wire.send(pid, hwnd, DROP_FILES, &self.payload(at, keys, entries), false);
            }
            waiting => {
                if let Some((id, _)) = waiting {
                    wire.abandon(pid, id);
                }
                wire.send(pid, hwnd, DRAG_DROP, &self.payload(at, keys, Vec::new()), false);
            }
        }
        true
    }
}

pub use crate::win32::shellfolder::SHELL_IDLIST;

/// What Explorer's data object offers for files: CF_HDROP, the first
/// one's name (`FileNameW`, `FileName`) for programs that look for those,
/// and their ID lists (`Shell IDList Array`, #663) for those that want
/// the shell's items.
pub fn file_entries(paths: &[&str]) -> Vec<(ClipFormat, Vec<u8>)> {
    let mut entries = vec![(ClipFormat::Standard(CF_HDROP), clipboard::dropfiles(paths, (0, 0), true))];
    if let Some(first) = paths.first() {
        let wide: Vec<u8> = first.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
        let ansi: Vec<u8> = crate::win32::unicode::string_to_cp(first).into_iter().chain([0]).collect();
        entries.push((ClipFormat::Named("FileNameW".into()), wide));
        entries.push((ClipFormat::Named("FileName".into()), ansi));
    }
    if let Some(cida) = crate::win32::shellfolder::cida(paths) {
        entries.push((ClipFormat::Named(SHELL_IDLIST.into()), cida));
    }
    entries
}

// ── Drop targets in this process ─────────────────────────────────────────

/// What takes a drop on a window of this process.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Local {
    #[default]
    None,
    /// The IDropTarget registered for `hwnd` (RegisterDragDrop).
    Ole { hwnd: u32, target: u32 },
    /// `hwnd` takes files the old way (DragAcceptFiles): WM_DROPFILES.
    Files { hwnd: u32 },
}

/// The window of this process under the screen point (inside `top`, a
/// top-level window, when given), and what takes a drop there: the drop
/// target of it or of the nearest window it is inside, else (when the
/// drag carries files) the nearest that accepts files.
pub fn local_at(ctx: &ApiContext, top: Option<u32>, at: (i32, i32), files: bool) -> (u32, Local) {
    use crate::win32::user::{child_at, top_level_at};
    let shared = ctx.shared.borrow();
    let gui = &shared.gui;
    let Some(top) = top.filter(|&t| gui.window(t).is_some()).or_else(|| top_level_at(gui, at.0, at.1)) else {
        return (0, Local::None);
    };
    // (The pointer may have left the window the drag was told of.)
    if gui.window(top).is_none_or(|w| !Rect::sized(w.x, w.y, w.width, w.height).contains(at.0, at.1)) {
        return (0, Local::None);
    }
    let under = child_at(gui, top, at.0, at.1);
    let mut hwnd = under;
    for _ in 0..64 {
        if let Some(&target) = shared.clipboard.drop_targets.get(&hwnd) {
            return (under, Local::Ole { hwnd, target });
        }
        match gui.window(hwnd) {
            Some(window) if window.parent != 0 => hwnd = window.parent,
            _ => break,
        }
    }
    drop(shared);
    if files {
        if let Some(hwnd) = clipboard::drop_target(ctx, under) {
            return (under, Local::Files { hwnd });
        }
    }
    (under, Local::None)
}

/// Call IDropTarget method `index` with a POINTL by value among its
/// arguments: two stack words in a 32-bit process, one register (x in its
/// low half) in a 64-bit one.
fn call_with_point(memory: &mut dyn GuestMemory, object: u32, index: u32, before: &[u32], at: (i32, i32), after: &[u32]) -> Option<u32> {
    if memory.ptr_size() == 8 {
        let vtable = memory.read_ptr(object)?;
        let method = memory.read_ptr(u32::try_from(vtable).ok()? + index * 8)?;
        let point = u64::from(at.0 as u32) | (u64::from(at.1 as u32) << 32);
        let args: Vec<u64> = std::iter::once(u64::from(object)).chain(before.iter().map(|&a| u64::from(a))).chain([point]).chain(after.iter().map(|&a| u64::from(a))).collect();
        return memory.call_guest_at(method, &args).map(|value| value as u32);
    }
    let args: Vec<u32> = before.iter().copied().chain([at.0 as u32, at.1 as u32]).chain(after.iter().copied()).collect();
    com_call(memory, object, index, &args)
}

/// A drag's calls of one drop target of this process, the effect going
/// in and out through `cell` (a DWORD of this process's memory).
struct Calls {
    cell: u32,
}

impl Calls {
    /// DragEnter: the effect it chose, None when it refused the drag.
    fn enter(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, local: Local, data: u32, keys: u32, at: (i32, i32), allowed: u32) -> Option<u32> {
        match local {
            Local::None => Some(DROPEFFECT_NONE),
            Local::Files { .. } => Some(DROPEFFECT_COPY & allowed),
            Local::Ole { target, .. } => {
                let _ = memory.write_u32(self.cell, allowed);
                let hr = call_with_point(memory, target, 3, &[data, keys], at, &[self.cell]).unwrap_or(E_INVALIDARG);
                let _ = ctx;
                (hr == S_OK).then(|| memory.read_u32(self.cell).unwrap_or(0) & allowed)
            }
        }
    }

    fn over(&self, memory: &mut dyn GuestMemory, local: Local, keys: u32, at: (i32, i32), allowed: u32) -> u32 {
        match local {
            Local::None => DROPEFFECT_NONE,
            Local::Files { .. } => DROPEFFECT_COPY & allowed,
            Local::Ole { target, .. } => {
                let _ = memory.write_u32(self.cell, allowed);
                call_with_point(memory, target, 4, &[keys], at, &[self.cell]);
                memory.read_u32(self.cell).unwrap_or(0) & allowed
            }
        }
    }

    fn leave(&self, memory: &mut dyn GuestMemory, local: Local) {
        if let Local::Ole { target, .. } = local {
            com_call(memory, target, 5, &[]);
        }
    }

    /// Drop: (its HRESULT, the effect).
    fn drop(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, local: Local, data: u32, files: &dyn Fn(&mut dyn GuestMemory) -> Vec<String>, keys: u32, at: (i32, i32), allowed: u32) -> (u32, u32) {
        match local {
            Local::None => (S_OK, DROPEFFECT_NONE),
            Local::Files { hwnd } => {
                let paths = files(memory);
                let names: Vec<&str> = paths.iter().map(String::as_str).collect();
                let (ox, oy) = crate::win32::user::client_screen_origin(&ctx.shared.borrow().gui, hwnd);
                let dropped = !names.is_empty() && clipboard::drop_files(ctx, memory, hwnd, &names, (at.0 - ox, at.1 - oy));
                (S_OK, if dropped { DROPEFFECT_COPY & allowed } else { DROPEFFECT_NONE })
            }
            Local::Ole { target, .. } => {
                let _ = memory.write_u32(self.cell, allowed);
                let hr = call_with_point(memory, target, 6, &[data, keys], at, &[self.cell]).unwrap_or(E_INVALIDARG);
                (hr, memory.read_u32(self.cell).unwrap_or(0) & allowed)
            }
        }
    }
}

/// The files a data object of this process offers (its CF_HDROP).
fn object_files(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: u32) -> Vec<String> {
    let layout = OleLayout::of(memory);
    let Some(scratch) = ctx.shared.borrow_mut().heap.alloc(64) else { return Vec::new() };
    let (format, medium) = (scratch, scratch + 32);
    let _ = memory.write_bytes(format, &layout.formatetc(CF_HDROP, TYMED_HGLOBAL));
    layout.write_medium(memory, medium, 0, 0);
    let mut paths = Vec::new();
    if com_call(memory, data, 3, &[format, medium]) == Some(S_OK) {
        let (tymed, handle, _) = layout.read_medium(memory, medium);
        if tymed == TYMED_HGLOBAL {
            if let Some(bytes) = clipboard::global_bytes(ctx, memory, handle) {
                paths = files_of(&[(ClipFormat::Standard(CF_HDROP), bytes)]);
            }
        }
        clipboard::release_medium(ctx, memory, medium);
    }
    ctx.shared.borrow_mut().heap.free(scratch);
    paths
}

/// Whether a data object of this process offers files (QueryGetData of
/// CF_HDROP).
fn object_has_files(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: u32) -> bool {
    let layout = OleLayout::of(memory);
    let Some(format) = ctx.shared.borrow_mut().heap.alloc(32) else { return false };
    let _ = memory.write_bytes(format, &layout.formatetc(CF_HDROP, TYMED_HGLOBAL));
    let offered = com_call(memory, data, 5, &[format]) == Some(S_OK);
    ctx.shared.borrow_mut().heap.free(format);
    offered
}

// ── RegisterDragDrop ─────────────────────────────────────────────────────

/// RegisterDragDrop(window, target): the target kept (and held) for the
/// drops on the window, once per window.
pub fn register(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, target: u32) -> u32 {
    if target == 0 {
        return E_INVALIDARG;
    }
    if !crate::win32::user::is_window(ctx, hwnd) {
        return 0x8004_0102; // DRAGDROP_E_INVALIDHWND
    }
    if ctx.shared.borrow().clipboard.drop_targets.contains_key(&hwnd) {
        return 0x8004_0101; // DRAGDROP_E_ALREADYREGISTERED
    }
    com_call(memory, target, 1, &[]);
    ctx.shared.borrow_mut().clipboard.drop_targets.insert(hwnd, target);
    S_OK
}

/// RevokeDragDrop(window): its target let go of.
pub fn revoke(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> u32 {
    let target = ctx.shared.borrow_mut().clipboard.drop_targets.remove(&hwnd);
    match target {
        Some(target) => {
            com_call(memory, target, 2, &[]);
            S_OK
        }
        None => 0x8004_0100, // DRAGDROP_E_NOTREGISTERED
    }
}

// ── DoDragDrop ───────────────────────────────────────────────────────────

/// The window under the pointer, as the drag tells one from another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Under {
    None,
    /// A window of the dragging program.
    Local(u32),
    /// Another program's top-level window (that program finds the window
    /// in it, and its target).
    Remote { pid: u32, hwnd: u32 },
    Shell,
}

/// The target the drag is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Current {
    None,
    Local(Local),
    Remote { pid: u32, hwnd: u32 },
    Shell,
}

struct Drag {
    data: u32,
    /// The program's IDropSource; none: the shell's default one
    /// (SHDoDragDrop without one).
    source: Option<u32>,
    allowed: u32,
    effect: u32,
    calls: Calls,
    escape: bool,
    keys: u32,
    at: (i32, i32),
    under: Under,
    current: Current,
    /// What the source offers, copied the first time the drag leaves its
    /// program.
    copy: Option<Vec<(ClipFormat, Vec<u8>)>>,
    session: u64,
    result: u32,
    done: bool,
    /// The drag image the source gave (or the default one a target's
    /// helper asked for), without a description.
    image: Option<std::sync::Arc<crate::win32::cursor::PointerImage>>,
    /// Whether the source lets targets describe the drop
    /// (DSH_ALLOWDROPDESCRIPTIONTEXT), and the description shown (#710).
    describes: bool,
    described: Option<DropDescription>,
    /// The program's pointer before the drag, given back when it ends.
    cursor: u32,
}

static SESSIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Drag {
    fn query_continue(&self, memory: &mut dyn GuestMemory) -> u32 {
        match self.source {
            Some(source) => com_call(memory, source, 3, &[self.escape as u32, self.keys]).unwrap_or(DRAGDROP_S_CANCEL),
            // The shell's: Esc cancels, letting go of the button drops.
            None if self.escape => DRAGDROP_S_CANCEL,
            None if self.keys & (MK_LBUTTON | MK_RBUTTON) == 0 => DRAGDROP_S_DROP,
            None => S_OK,
        }
    }

    fn under_at(&self, ctx: &ApiContext) -> Under {
        let me = ctx.shared.borrow().pid;
        let (x, y) = self.at;
        match over_at(x, y) {
            Some(Over::Nothing) => Under::None,
            Some(Over::Shell) => Under::Shell,
            Some(Over::Program { pid, hwnd }) if pid != me => Under::Remote { pid, hwnd },
            Some(Over::Program { hwnd, .. }) => match local_at(ctx, Some(hwnd), self.at, false).0 {
                0 => Under::None,
                under => Under::Local(under),
            },
            None => match local_at(ctx, None, self.at, false).0 {
                0 => Under::None,
                under => Under::Local(under),
            },
        }
    }

    /// What the source offers, copied (once).
    fn copy(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<(ClipFormat, Vec<u8>)> {
        if self.copy.is_none() {
            let entries = clipboard::read_object(ctx, memory, self.data);
            if trace() {
                for (format, bytes) in &entries {
                    eprintln!("[dragdrop] the source offers {format:?}: {} bytes", bytes.len());
                }
            }
            self.copy = Some(entries);
        }
        self.copy.clone().unwrap_or_default()
    }

    fn payload(&self, entries: Vec<(ClipFormat, Vec<u8>)>) -> Payload {
        Payload { session: self.session, at: self.at, keys: self.keys, allowed: self.allowed, entries }
    }

    /// Send another program's window a drag message and wait for its
    /// target's answer, answering meanwhile what its target asks of the
    /// source (each file's FileContents, #680). A drop is waited for as
    /// long as the shell's (Windows' Drop is done when it returns).
    fn remote(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, pid: u32, hwnd: u32, message: u32, entries: Vec<(ClipFormat, Vec<u8>)>) -> Option<u32> {
        let payload = self.payload(entries);
        let (session, data) = (self.session, self.data);
        let files = virtual_files(self.copy.as_deref().unwrap_or_default());
        let wait = if message == DRAG_DROP { SHELL_WAIT_MS } else { REMOTE_WAIT_MS };
        send_remote(ctx, memory, pid, hwnd, message, &payload, wait, &mut |ctx, memory| answer_asks(ctx, memory, session, data, &files))
    }

    fn enter(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, under: Under) {
        self.under = under;
        self.current = Current::None;
        match under {
            Under::None => {}
            Under::Local(hwnd) => {
                let top = ctx.shared.borrow().gui.top_level_for(hwnd).unwrap_or(hwnd);
                let files = object_has_files(ctx, memory, self.data);
                let (_, local) = local_at(ctx, Some(top), self.at, files);
                if local == Local::None {
                    self.current = Current::Local(Local::None);
                    return;
                }
                match self.calls.enter(ctx, memory, local, self.data, self.keys, self.at, self.allowed) {
                    Some(effect) => {
                        self.effect = effect;
                        self.current = Current::Local(local);
                    }
                    // A target that refuses the drag: none, and it is
                    // asked again when the pointer moves to another window.
                    None => self.under = Under::None,
                }
            }
            Under::Remote { pid, hwnd } => {
                let entries = self.copy(ctx, memory);
                let effect = self.remote(ctx, memory, pid, hwnd, DRAG_ENTER, entries);
                self.current = Current::Remote { pid, hwnd };
                self.effect = effect.filter(|&e| e != NO_TARGET).unwrap_or(0) & self.allowed;
            }
            // The shell takes files, files that are not on a disk, a
            // picture or text (#662).
            Under::Shell => {
                let entries = self.copy(ctx, memory);
                let takes = shell_takes(&entries);
                self.current = if takes == ShellTakes::Nothing { Current::None } else { Current::Shell };
                self.effect = shell_drop_effect(&takes, self.keys, self.allowed);
            }
        }
    }

    fn over(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        match self.current {
            Current::None | Current::Local(Local::None) => {}
            Current::Local(local) => self.effect = self.calls.over(memory, local, self.keys, self.at, self.allowed),
            Current::Remote { pid, hwnd } => {
                let effect = self.remote(ctx, memory, pid, hwnd, DRAG_OVER, Vec::new());
                self.effect = effect.filter(|&e| e != NO_TARGET).unwrap_or(0) & self.allowed;
            }
            Current::Shell => self.effect = shell_drop_effect(&shell_takes(self.copy.as_deref().unwrap_or_default()), self.keys, self.allowed),
        }
    }

    fn leave(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        match std::mem::replace(&mut self.current, Current::None) {
            Current::Local(local) => self.calls.leave(memory, local),
            Current::Remote { pid, hwnd } => {
                self.remote(ctx, memory, pid, hwnd, DRAG_LEAVE, Vec::new());
            }
            Current::None | Current::Shell => {}
        }
        // What the target it left said is not said any more.
        set_description(self.session, None);
        self.under = Under::None;
    }

    fn has_target(&self) -> bool {
        !matches!(self.current, Current::None | Current::Local(Local::None))
    }

    /// GiveFeedback, and OLE's pointer for the effect when the source
    /// asks for the default ones.
    fn feedback(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        if !self.has_target() {
            self.effect = DROPEFFECT_NONE;
        }
        let hr = match self.source {
            Some(source) => com_call(memory, source, 4, &[self.effect]).unwrap_or(DRAGDROP_S_USEDEFAULTCURSORS),
            None => DRAGDROP_S_USEDEFAULTCURSORS,
        };
        if hr == DRAGDROP_S_USEDEFAULTCURSORS {
            let shared = ctx.shared.borrow();
            shared.gui.shown.set_cursor_handle(cursor_for(self.effect).handle());
            shared.gui.shown.mark_layer_changed();
        }
    }

    /// The drag is over for the pointer (as ole32's drag_end releases the
    /// capture before it calls Drop, and the target helper's Drop hides
    /// the image): no drag image, the program's own pointer, the mouse
    /// and keyboard the desktop's again. Done before a drop, so that a
    /// target that asks something meanwhile (the shell's Replace or Skip,
    /// #722) is asked without the image under the pointer.
    fn release(&self, ctx: &ApiContext) {
        let shared = ctx.shared.borrow();
        shared.gui.shown.set_in_drag(false);
        shared.gui.shown.set_drag_image(None);
        shared.gui.shown.set_cursor_handle(self.cursor);
        shared.gui.shown.mark_layer_changed();
    }

    /// The drag ends with the source's answer `result`: a drop the target
    /// would take is dropped, anything else left.
    fn end(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, result: u32) {
        self.done = true;
        self.result = result;
        self.release(ctx);
        if !self.has_target() {
            self.leave(ctx, memory);
            self.effect = DROPEFFECT_NONE;
            return;
        }
        if result != DRAGDROP_S_DROP || self.effect == DROPEFFECT_NONE {
            self.leave(ctx, memory);
            self.effect = DROPEFFECT_NONE;
            return;
        }
        match std::mem::replace(&mut self.current, Current::None) {
            Current::Local(local) => {
                let data = self.data;
                let files = move |memory: &mut dyn GuestMemory| object_files(ctx, memory, data);
                let (hr, effect) = self.calls.drop(ctx, memory, local, data, &files, self.keys, self.at, self.allowed);
                self.effect = effect;
                if hr & 0x8000_0000 != 0 {
                    self.result = hr;
                }
            }
            Current::Remote { pid, hwnd } => {
                let effect = self.remote(ctx, memory, pid, hwnd, DRAG_DROP, Vec::new());
                self.effect = effect.filter(|&e| e != NO_TARGET).unwrap_or(0) & self.allowed;
            }
            Current::Shell => {
                // The bytes of files that are not on a disk, asked for now
                // that they are dropped (as Explorer asks).
                let entries = self.copy(ctx, memory);
                let effect = shell_drop_effect(&shell_takes(&entries), self.keys, self.allowed);
                let entries = with_contents(ctx, memory, self.data, entries);
                let id = SESSIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if trace() {
                    eprintln!("[dragdrop] dropped on the shell: {:?}, effect {effect:#x}", files_of(&entries));
                }
                with_shell_drops(|drops| drops.push(ShellDrop { id, at: self.at, keys: self.keys, effect, entries }));
                self.effect = effect;
                wait_for_shell(ctx, memory, id);
            }
            Current::None => {}
        }
    }

    /// The drop description the target under the pointer gives (#710):
    /// one in another program sets it on its copy of the data object, one
    /// here on the source's own; over the desktop, the shell's ("Copy to
    /// Desktop", as Explorer's).
    fn description(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<DropDescription> {
        let described = match self.current {
            Current::Remote { .. } => description_of(self.session),
            Current::Local(_) if self.has_target() => object_bytes(ctx, memory, self.data, DROP_DESCRIPTION).and_then(|b| DropDescription::parse(&b)),
            Current::Shell => shell_description(self.effect),
            _ => None,
        };
        described.filter(DropDescription::shows)
    }

    /// The image under the pointer, kept up: the default one a target's
    /// helper asked for when the source gave none, and the drop
    /// description, if the source lets targets give one (#710).
    fn show_image(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        let mut changed = false;
        if self.image.is_none() && image_wanted(self.session) {
            let entries = self.copy(ctx, memory);
            self.image = default_image(&entries).map(std::sync::Arc::new);
            changed = self.image.is_some();
        }
        let described = if self.describes { self.description(ctx, memory) } else { None };
        if described == self.described && !changed {
            return;
        }
        if trace() {
            eprintln!("[dragdrop] drop description {described:?}");
        }
        self.described = described;
        let image = match &self.described {
            Some(description) => Some(std::sync::Arc::new(description.image(self.image.as_deref()))),
            None => self.image.clone(),
        };
        ctx.shared.borrow().gui.shown.replace_drag_image(image);
    }

    /// One step of the drag (ole32's OLEDD_TrackStateChange).
    fn step(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        let under = self.under_at(ctx);
        let result = self.query_continue(memory);
        if trace() {
            eprintln!("[dragdrop] at {:?} keys {:#x} escape {} under {under:?}: QueryContinueDrag {result:#x}", self.at, self.keys, self.escape);
        }
        if under != self.under && (result == S_OK || result == DRAGDROP_S_DROP) {
            if self.current != Current::None {
                self.leave(ctx, memory);
            }
            if under != Under::None {
                self.enter(ctx, memory, under);
            } else {
                self.under = Under::None;
            }
            self.feedback(ctx, memory);
        }
        if result == S_OK {
            self.over(ctx, memory);
            self.feedback(ctx, memory);
        } else {
            self.end(ctx, memory, result);
        }
    }
}

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_DRAG").is_some()
}

/// Wait until the shell is done with drop `id` (with a desktop to do it:
/// not in the headless runner), answering what is sent meanwhile.
fn wait_for_shell(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u64) {
    if !memory.has_host() {
        return;
    }
    let since = crate::win32::clock::uptime_us();
    while !take_shell_done(id) {
        let waited = crate::win32::clock::uptime_us().saturating_sub(since) / 1000;
        if memory.stopping() || waited >= SHELL_WAIT_MS {
            if trace() {
                eprintln!("[dragdrop] the shell did not take drop {id} in {waited} ms");
            }
            return;
        }
        crate::win32::user::deliver_sent(ctx, memory);
        memory.pump(true);
    }
}

/// DoDragDrop(data, source, allowed effects, &effect); `source` None for
/// the shell's default drop source (SHDoDragDrop without one).
pub fn do_drag_drop(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: u32, source: Option<u32>, allowed: u32, effect_out: u32) -> u32 {
    if data == 0 || source == Some(0) || effect_out == 0 {
        return E_INVALIDARG;
    }
    let Some(cell) = ctx.shared.borrow_mut().heap.alloc(4) else { return E_OUTOFMEMORY };
    let (at, keys) = {
        let shared = ctx.shared.borrow();
        (shared.gui.cursor, key_state(&shared.gui.keys))
    };
    let cursor = ctx.shared.borrow().gui.shown.cursor_handle();
    let mut drag = Drag {
        data,
        source,
        allowed,
        effect: DROPEFFECT_NONE,
        calls: Calls { cell },
        escape: false,
        keys,
        at,
        under: Under::None,
        current: Current::None,
        copy: None,
        session: SESSIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        result: DRAGDROP_S_CANCEL,
        done: false,
        image: drag_image_of(ctx, data),
        describes: ctx.shared.borrow_mut().ext.get_mut::<Describable>().0.contains(&data),
        described: None,
        cursor,
    };
    // Targets in other programs may ask for its files meanwhile (#680).
    let me = ctx.shared.borrow().pid;
    with_asks(|asks| asks.live.push((drag.session, me)));
    // As ole32's drag loop has the mouse captured: every input is the
    // drag's (the desktop gives the program all of it meanwhile).
    // The image the source helper was given for the data object goes
    // along under the pointer (#666).
    {
        let shared = ctx.shared.borrow();
        shared.gui.shown.set_drag_image(drag.image.clone());
        shared.gui.shown.set_in_drag(true);
    }
    let mut quiet = 0;
    while !drag.done {
        drag.step(ctx, memory);
        if drag.done {
            break;
        }
        drag.show_image(ctx, memory);
        use crate::win32::user::Waited;
        match crate::win32::user::next_raw_input_timed(ctx, memory, DRAG_TICK_US) {
            Waited::Input(RawInput::Key { vk: 0x1B, down: true, .. }) => drag.escape = true,
            Waited::Input(_) => {}
            // The pointer rests: the target hears DragOver again (it may
            // scroll, or change its mind), as ole32's timer has it.
            Waited::Tick => {}
            // No more input (the program is ending, or a script ran out):
            // as if Esc were pressed; a source that goes on is cancelled.
            Waited::Stopped => {
                quiet += 1;
                drag.escape = true;
                if quiet > 1 || memory.stopping() {
                    drag.end(ctx, memory, DRAGDROP_S_CANCEL);
                    break;
                }
            }
        }
        let files = virtual_files(drag.copy.as_deref().unwrap_or_default());
        answer_asks(ctx, memory, drag.session, drag.data, &files);
        let shared = ctx.shared.borrow();
        drag.at = shared.gui.cursor;
        drag.keys = key_state(&shared.gui.keys);
    }
    // Asked no more: what is still asked is answered with nothing.
    drag_over(drag.session);
    drag.release(ctx);
    ctx.shared.borrow_mut().heap.free(cell);
    ctx.shared.borrow_mut().ext.get_mut::<DragImages>().0.remove(&data);
    ctx.shared.borrow_mut().ext.get_mut::<Describable>().0.remove(&data);
    let _ = memory.write_u32(effect_out, drag.effect);
    if trace() {
        eprintln!("[dragdrop] DoDragDrop ends {:#x}, effect {:#x}", drag.result, drag.effect);
    }
    drag.result
}

/// Send a drag message to process `pid`'s window `hwnd` and wait (here:
/// a modal loop cannot come off the CPU) for its target's answer, at most
/// `wait_ms` since it last heard from it (`serve` answers what the target
/// asks meanwhile: true when it asked). None when it did not answer.
#[allow(clippy::too_many_arguments)]
fn send_remote(ctx: &ApiContext, memory: &mut dyn GuestMemory, pid: u32, hwnd: u32, message: u32, payload: &Payload, wait_ms: u64, serve: &mut dyn FnMut(&ApiContext, &mut dyn GuestMemory) -> bool) -> Option<u32> {
    use crate::win32::xmsg::{abandon, deliver_to, take_answer, Kind, Message};
    let me = ctx.shared.borrow().pid;
    let thread = memory.current_thread();
    let bytes = payload.encode();
    if !crate::win32::kobj::with(|k| k.answers(pid)) {
        return None;
    }
    let id = deliver_to(pid, Message { id: 0, high: (0, 0), from: me, thread, hwnd, message, wparam: bytes.len() as u32, lparam: 1, wide: true, kind: Kind::Sent, data: Some(bytes) });
    let mut since = crate::win32::clock::uptime_us();
    loop {
        crate::win32::user::deliver_sent(ctx, memory);
        if serve(ctx, memory) {
            since = crate::win32::clock::uptime_us();
        }
        if let Some(reply) = take_answer(id) {
            return Some(reply.result);
        }
        let waited = crate::win32::clock::uptime_us().saturating_sub(since) / 1000;
        if memory.stopping() || !crate::win32::kobj::with(|k| k.answers(pid)) || waited >= wait_ms {
            abandon(pid, id);
            return None;
        }
        memory.pump(true);
    }
}

// ── Files a target in another program asks the source for (#680) ────────

/// What targets in other programs ask of the sources of the drags going
/// on: as on Windows a target's `GetData(FileContents, lindex)` reaches
/// the source's own data object (cross-process COM), the source's drag
/// loop reads file `lindex` from it when asked, while the drag goes on
/// (during DragOver, at the Drop), not only a copy taken at its start.
struct Asks {
    /// The drags going on: their session and the source's process.
    live: Vec<(u64, u32)>,
    next: u64,
    /// Asked, not answered yet: (ask, session, file index).
    asked: Vec<(u64, u64, u32)>,
    /// Answered: (ask, the file's bytes; None, the source has none).
    answered: Vec<(u64, Option<Vec<u8>>)>,
    /// The drop description a target in another program set (#710).
    described: Vec<(u64, DropDescription)>,
    /// The drags a target's IDropTargetHelper wants an image of (#710).
    wanted: Vec<u64>,
}

impl Asks {
    const fn new() -> Self {
        Asks { live: Vec::new(), next: 0, asked: Vec::new(), answered: Vec::new(), described: Vec::new(), wanted: Vec::new() }
    }
}

/// Drag `session`'s target set (or, None, took back) its drop description.
fn set_description(session: u64, description: Option<DropDescription>) {
    with_asks(|asks| {
        asks.described.retain(|d| d.0 != session);
        if let Some(description) = description {
            asks.described.push((session, description));
        }
    });
}

fn description_of(session: u64) -> Option<DropDescription> {
    with_asks(|asks| asks.described.iter().find(|d| d.0 == session).map(|d| d.1.clone()))
}

/// A target's IDropTargetHelper::DragEnter of drag `session`: the drag
/// shows an image, the default one if its source gave none.
fn want_image(session: u64) {
    with_asks(|asks| {
        if !asks.wanted.contains(&session) {
            asks.wanted.push(session);
        }
    });
}

fn image_wanted(session: u64) -> bool {
    with_asks(|asks| asks.wanted.contains(&session))
}

static ASKS: Mutex<Asks> = Mutex::new(Asks::new());
#[cfg(any(test, feature = "testing"))]
thread_local! {
    static TEST_ASKS: Mutex<Asks> = const { Mutex::new(Asks::new()) };
    /// A unit test's source process: run while a target waits for it.
    static TEST_SOURCE: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
}

fn with_asks<T>(f: impl FnOnce(&mut Asks) -> T) -> T {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_ASKS.with(|a| f(&mut a.lock().unwrap_or_else(PoisonError::into_inner)));
    }
    f(&mut ASKS.lock().unwrap_or_else(PoisonError::into_inner))
}

/// How long a target waits for the source to read a file it asked for:
/// a source that hangs does not hang the target for good.
const ASK_WAIT_MS: u64 = 30_000;

/// Drag `session` is over: what its targets still ask is answered with
/// nothing, and they ask no more.
fn drag_over(session: u64) {
    with_asks(|asks| {
        asks.live.retain(|&(s, _)| s != session);
        asks.described.retain(|d| d.0 != session);
        asks.wanted.retain(|&s| s != session);
        let gone: Vec<u64> = asks.asked.iter().filter(|a| a.1 == session).map(|a| a.0).collect();
        asks.asked.retain(|a| a.1 != session);
        asks.answered.extend(gone.into_iter().map(|id| (id, None)));
    });
}

/// The source's side: read each file the targets asked for of drag
/// `session` from its data object `data` (`files`, what its descriptor
/// names: a folder has no bytes). The target gets every byte the source
/// gives, as cross-process COM hands it the source's stream: the size a
/// descriptor names is only what the source expects (Firefox names 0 for
/// a picture it has shown before, and gives all of it). Whether any was
/// asked.
fn answer_asks(ctx: &ApiContext, memory: &mut dyn GuestMemory, session: u64, data: u32, files: &[Virtual]) -> bool {
    let asked: Vec<(u64, u32)> = with_asks(|asks| {
        let mine = asks.asked.iter().filter(|a| a.1 == session).map(|a| (a.0, a.2)).collect();
        asks.asked.retain(|a| a.1 != session);
        mine
    });
    for &(id, index) in &asked {
        let file = files.get(index as usize);
        let bytes = if file.is_some_and(|f| f.dir) { None } else { object_file_contents(ctx, memory, data, index, None) };
        if trace() {
            eprintln!("[dragdrop] a target asked for FileContents {index} (its descriptor's size {:?}): {:?} bytes", file.and_then(|f| f.size), bytes.as_ref().map(Vec::len));
        }
        with_asks(|asks| asks.answered.push((id, bytes)));
    }
    !asked.is_empty()
}

/// The target's side: ask the source of drag `session` for file `index`
/// and wait for its bytes. None when the drag is not going on any more,
/// the source has no such file, or it did not answer.
fn ask_source(ctx: &ApiContext, memory: &mut dyn GuestMemory, session: u64, index: u32) -> Option<Vec<u8>> {
    let pid = with_asks(|asks| asks.live.iter().find(|l| l.0 == session).map(|l| l.1))?;
    let id = with_asks(|asks| {
        asks.next += 1;
        asks.asked.push((asks.next, session, index));
        asks.next
    });
    let since = crate::win32::clock::uptime_us();
    loop {
        if let Some(bytes) = with_asks(|asks| asks.answered.iter().position(|a| a.0 == id).map(|at| asks.answered.remove(at).1)) {
            return bytes;
        }
        let waited = crate::win32::clock::uptime_us().saturating_sub(since) / 1000;
        if !drag_going_on(session) || memory.stopping() || waited >= ASK_WAIT_MS || !source_alive(pid) {
            with_asks(|asks| {
                asks.asked.retain(|a| a.0 != id);
                asks.answered.retain(|a| a.0 != id);
            });
            return None;
        }
        #[cfg(any(test, feature = "testing"))]
        if crate::unit_tests() {
            let source = TEST_SOURCE.with(|s| s.borrow_mut().take());
            let Some(mut source) = source else { continue };
            source();
            TEST_SOURCE.with(|s| *s.borrow_mut() = Some(source));
            continue;
        }
        // (What is sent to this program meanwhile is answered.)
        crate::win32::user::deliver_sent(ctx, memory);
        memory.pump(true);
    }
}

/// Whether drag `session` of a program goes on (its source answers).
fn drag_going_on(session: u64) -> bool {
    with_asks(|asks| asks.live.iter().any(|l| l.0 == session))
}

fn source_alive(pid: u32) -> bool {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return true;
    }
    crate::win32::kobj::with(|k| k.answers(pid))
}

// ── A drag served for another program ────────────────────────────────────

/// The drag another program (or the shell) sends this one.
#[derive(Default)]
struct Served {
    session: u64,
    entries: Vec<(ClipFormat, Vec<u8>)>,
    /// The data object its targets are given (a copy of the source's).
    object: u32,
    under: u32,
    local: Local,
    cell: u32,
}

/// A drag message for window `hwnd` (`len` bytes at `lparam`), on the
/// window's thread: what its target answers (the effect, or
/// [`NO_TARGET`]).
pub fn serve(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, message: u32, len: u32, lparam: u32) -> u32 {
    let Some(payload) = memory.read_bytes(lparam, len as usize).and_then(|b| Payload::decode(&b)) else { return NO_TARGET };
    if trace() {
        eprintln!("[dragdrop] serve {message:#x} for {hwnd:#x} at {:?} keys {:#x} allowed {:#x}, {} formats", payload.at, payload.keys, payload.allowed, payload.entries.len());
    }
    let state = std::mem::take(ctx.shared.borrow_mut().ext.get_mut::<Served>());
    let (state, answer) = serve_with(ctx, memory, state, hwnd, message, payload);
    *ctx.shared.borrow_mut().ext.get_mut::<Served>() = state;
    answer
}

fn serve_with(ctx: &ApiContext, memory: &mut dyn GuestMemory, mut state: Served, hwnd: u32, message: u32, payload: Payload) -> (Served, u32) {
    if state.cell == 0 {
        state.cell = ctx.shared.borrow_mut().heap.alloc(4).unwrap_or(0);
    }
    let calls = Calls { cell: state.cell };
    let close = |ctx: &ApiContext, memory: &mut dyn GuestMemory, state: &mut Served| {
        if state.object != 0 {
            com_call(memory, state.object, 2, &[]);
            let _ = ctx;
        }
        state.object = 0;
        state.local = Local::None;
        state.under = 0;
        state.entries.clear();
    };
    match message {
        DRAG_ENTER | DROP_FILES => {
            if state.object != 0 {
                calls.leave(memory, state.local);
                close(ctx, memory, &mut state);
            }
            state.session = payload.session;
            state.entries = payload.entries.clone();
            state.object = snapshot_object(ctx, memory, state.entries.clone());
            snapshot_live(ctx, state.object, payload.session);
            let files = !files_of(&state.entries).is_empty();
            let (under, local) = local_at(ctx, Some(hwnd), payload.at, files);
            state.under = under;
            let mut effect = match calls.enter(ctx, memory, local, state.object, payload.keys, payload.at, payload.allowed) {
                Some(effect) => {
                    state.local = local;
                    effect
                }
                None => {
                    state.local = Local::None;
                    NO_TARGET
                }
            };
            if message == DROP_FILES {
                // The shell's drop: over, and dropped at once.
                if state.local != Local::None {
                    effect = calls.over(memory, state.local, payload.keys, payload.at, payload.allowed);
                    if effect != DROPEFFECT_NONE {
                        let entries = state.entries.clone();
                        let files = move |_: &mut dyn GuestMemory| files_of(&entries);
                        effect = calls.drop(ctx, memory, state.local, state.object, &files, payload.keys, payload.at, payload.allowed).1;
                    } else {
                        calls.leave(memory, state.local);
                    }
                }
                close(ctx, memory, &mut state);
                return (state, effect);
            }
            if state.local == Local::None && effect != NO_TARGET {
                effect = NO_TARGET;
            }
            (state, effect)
        }
        DRAG_OVER => {
            if state.object == 0 || state.session != payload.session {
                return (state, NO_TARGET);
            }
            // Another window of this program under the pointer: its target.
            let files = !files_of(&state.entries).is_empty();
            let (under, local) = local_at(ctx, Some(hwnd), payload.at, files);
            if under != state.under {
                state.under = under;
                if local != state.local {
                    calls.leave(memory, state.local);
                    state.local = match calls.enter(ctx, memory, local, state.object, payload.keys, payload.at, payload.allowed) {
                        Some(_) => local,
                        None => Local::None,
                    };
                }
            }
            if state.local == Local::None {
                return (state, NO_TARGET);
            }
            let effect = calls.over(memory, state.local, payload.keys, payload.at, payload.allowed);
            (state, effect)
        }
        DRAG_LEAVE => {
            if state.session == payload.session && state.object != 0 {
                calls.leave(memory, state.local);
                close(ctx, memory, &mut state);
            }
            (state, 0)
        }
        DRAG_DROP => {
            if state.session != payload.session || state.object == 0 {
                return (state, NO_TARGET);
            }
            let entries = state.entries.clone();
            let files = move |_: &mut dyn GuestMemory| files_of(&entries);
            let (_, effect) = calls.drop(ctx, memory, state.local, state.object, &files, payload.keys, payload.at, payload.allowed);
            close(ctx, memory, &mut state);
            (state, effect)
        }
        _ => (state, NO_TARGET),
    }
}

// ── The data object a target in another process is given ─────────────────

/// The copies of sources' data objects this process holds, by object:
/// its reference count and what it offers.
#[derive(Default)]
struct Snapshots {
    objects: std::collections::HashMap<u32, Snapshot>,
}

struct Snapshot {
    refs: u32,
    entries: Vec<(ClipFormat, Vec<u8>)>,
    /// The drag whose source is asked for each file's FileContents while
    /// it goes on (#680).
    live: Option<u64>,
}

/// An IDataObject (`DropData_`) offering `entries`, with one reference.
pub fn snapshot_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, entries: Vec<(ClipFormat, Vec<u8>)>) -> u32 {
    let object = crate::win32::ole::com_object_of(ctx, memory, DATA_METHODS, "DropData_", 0);
    if object != 0 {
        ctx.shared.borrow_mut().ext.get_mut::<Snapshots>().objects.insert(object, Snapshot { refs: 1, entries, live: None });
    }
    object
}

/// The snapshot `object` is of drag `session` of a program: its files'
/// FileContents are asked of the source while the drag goes on.
fn snapshot_live(ctx: &ApiContext, object: u32, session: u64) {
    if let Some(snapshot) = ctx.shared.borrow_mut().ext.get_mut::<Snapshots>().objects.get_mut(&object) {
        snapshot.live = Some(session);
    }
}

/// The bytes of format `cf` a snapshot offers (with the text and DIB
/// forms Windows makes of each other); FileContents: file `lindex`'s,
/// asked of the source while its drag goes on (#680).
fn snapshot_bytes(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, cf: u32, lindex: i32) -> Option<Vec<u8>> {
    let format = clipboard::format_of(ctx, cf);
    let (entries, live) = {
        let mut shared = ctx.shared.borrow_mut();
        let snapshot = shared.ext.get_mut::<Snapshots>().objects.get(&object)?;
        (snapshot.entries.clone(), snapshot.live)
    };
    if format == ClipFormat::Named(FILE_CONTENTS.into()) {
        let index = u32::try_from(lindex).ok()?;
        // A program's drag: its source is asked while the drag goes on
        // (what the copy took of FileContents without an index is no
        // file's).
        if let Some(session) = live {
            return ask_source(ctx, memory, session, index);
        }
        return contents_of(&entries).get(index as usize).map(|b| b.to_vec());
    }
    let stored = |cf: u32| {
        let format = clipboard::format_of(ctx, cf);
        entries.iter().find(|(f, _)| *f == format).map(|(_, b)| b.clone())
    };
    match format {
        ClipFormat::Standard(cf) => clipboard::convert(cf, &stored),
        named => entries.iter().find(|(f, _)| *f == named).map(|(_, b)| b.clone()),
    }
}

const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_IDATAOBJECT: [u8; 16] = [0x0E, 0x01, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

/// The method `method` of a `DropData_` data object, `args[0]` the object.
pub fn data_method(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, args: &[u32]) -> u32 {
    let this = args[0];
    let layout = OleLayout::of(memory);
    match method {
        "QueryInterface" => {
            let iid = memory.read_bytes(args[1], 16).unwrap_or_default();
            let found = iid == IID_IUNKNOWN || iid == IID_IDATAOBJECT;
            if args[2] != 0 {
                let _ = memory.write_ptr(args[2], if found { u64::from(this) } else { 0 });
            }
            if !found {
                return E_NOINTERFACE;
            }
            data_method(ctx, memory, "AddRef", &[this]);
            S_OK
        }
        "AddRef" => {
            let mut shared = ctx.shared.borrow_mut();
            match shared.ext.get_mut::<Snapshots>().objects.get_mut(&this) {
                Some(snapshot) => {
                    snapshot.refs += 1;
                    snapshot.refs
                }
                None => 0,
            }
        }
        "Release" => {
            let gone = {
                let mut shared = ctx.shared.borrow_mut();
                let objects = &mut shared.ext.get_mut::<Snapshots>().objects;
                match objects.get_mut(&this) {
                    Some(snapshot) => {
                        snapshot.refs = snapshot.refs.saturating_sub(1);
                        let left = snapshot.refs;
                        if left == 0 {
                            objects.remove(&this);
                        }
                        Some(left)
                    }
                    None => None,
                }
            };
            match gone {
                Some(0) => {
                    ctx.shared.borrow_mut().heap.free(this);
                    0
                }
                Some(left) => left,
                None => 0,
            }
        }
        "GetData" | "QueryGetData" => {
            let (cf, tymed) = layout.read_formatetc(memory, args[1]);
            let lindex = read_lindex(layout, memory, args[1]);
            // Whether it is offered: a file's bytes are not read for that.
            if method == "QueryGetData" && clipboard::format_of(ctx, cf) == ClipFormat::Named(FILE_CONTENTS.into()) {
                let offered = ctx.shared.borrow_mut().ext.get_mut::<Snapshots>().objects.get(&this).is_some_and(|s| s.entries.iter().any(|(f, _)| *f == ClipFormat::Named(FILE_CONTENTS.into())));
                return if !offered { DV_E_FORMATETC } else if tymed & TYMED_HGLOBAL == 0 { DV_E_TYMED } else { S_OK };
            }
            let Some(bytes) = snapshot_bytes(ctx, memory, this, cf, lindex) else { return DV_E_FORMATETC };
            if tymed & TYMED_HGLOBAL == 0 {
                return DV_E_TYMED;
            }
            if method == "QueryGetData" {
                return S_OK;
            }
            let Some(handle) = ctx.shared.borrow_mut().heap.alloc(bytes.len().max(1) as u32) else { return E_OUTOFMEMORY };
            let _ = memory.write_bytes(handle, &bytes);
            layout.write_medium(memory, args[2], TYMED_HGLOBAL, handle);
            S_OK
        }
        "GetCanonicalFormatEtc" => {
            if args[2] != 0 {
                if let Some(bytes) = memory.read_bytes(args[1], layout.formatetc_size() as usize) {
                    let _ = memory.write_bytes(args[2], &bytes);
                    let _ = memory.write_ptr(args[2] + memory.ptr_size(), 0);
                }
            }
            DATA_S_SAMEFORMATETC
        }
        // SetData(format, medium, release): kept ("Performed DropEffect",
        // "DropDescription" and the like a target sets).
        "SetData" => {
            let (cf, _) = layout.read_formatetc(memory, args[1]);
            let (tymed, handle, _) = layout.read_medium(memory, args[2]);
            if tymed != TYMED_HGLOBAL {
                return DV_E_TYMED;
            }
            let bytes = clipboard::global_bytes(ctx, memory, handle).unwrap_or_default();
            let format = clipboard::format_of(ctx, cf);
            // A drop description reaches the source of the drag, which
            // shows it (#710).
            let live = ctx.shared.borrow_mut().ext.get_mut::<Snapshots>().objects.get(&this).and_then(|s| s.live);
            if let (Some(session), true) = (live, format == ClipFormat::Named(DROP_DESCRIPTION.into())) {
                set_description(session, DropDescription::parse(&bytes));
            }
            if let Some(snapshot) = ctx.shared.borrow_mut().ext.get_mut::<Snapshots>().objects.get_mut(&this) {
                snapshot.entries.retain(|(f, _)| *f != format);
                snapshot.entries.push((format, bytes));
            }
            if args[3] != 0 {
                clipboard::release_medium(ctx, memory, args[2]);
            }
            S_OK
        }
        "EnumFormatEtc" => {
            if args[1] != 1 {
                if args[2] != 0 {
                    let _ = memory.write_ptr(args[2], 0);
                }
                return 0x8000_4001; // E_NOTIMPL
            }
            let formats: Vec<ClipFormat> = ctx.shared.borrow_mut().ext.get_mut::<Snapshots>().objects.get(&this).map(|s| s.entries.iter().map(|(f, _)| f.clone()).collect()).unwrap_or_default();
            let ids: Vec<u32> = formats.iter().map(|f| clipboard::id_of(ctx, f)).collect();
            let enumerator = crate::win32::ole::format_enumerator(ctx, memory, &ids, 0);
            if args[2] != 0 {
                let _ = memory.write_ptr(args[2], u64::from(enumerator));
            }
            if enumerator == 0 {
                E_OUTOFMEMORY
            } else {
                S_OK
            }
        }
        "GetDataHere" => 0x8000_4001,
        _ => OLE_E_ADVISENOTSUPPORTED,
    }
}

/// The `DropData_` methods (IDataObject's order).
pub const DATA_METHODS: &[&str] = &[
    "DropData_QueryInterface",
    "DropData_AddRef",
    "DropData_Release",
    "DropData_GetData",
    "DropData_GetDataHere",
    "DropData_QueryGetData",
    "DropData_GetCanonicalFormatEtc",
    "DropData_SetData",
    "DropData_EnumFormatEtc",
    "DropData_DAdvise",
    "DropData_DUnadvise",
    "DropData_EnumDAdvise",
];

/// Their argument counts, `this` included.
pub fn data_arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "DropData_AddRef" | "DropData_Release" => 1,
        "DropData_QueryGetData" | "DropData_DUnadvise" | "DropData_EnumDAdvise" => 2,
        "DropData_QueryInterface" | "DropData_GetData" | "DropData_GetDataHere" | "DropData_GetCanonicalFormatEtc" | "DropData_EnumFormatEtc" => 3,
        "DropData_SetData" => 4,
        "DropData_DAdvise" => 5,
        _ => return None,
    })
}

// ── Drag images: CLSID_DragDropHelper (#666) ─────────────────────────────

/// A GUID's bytes from its parts, as Windows keeps one.
const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> [u8; 16] {
    let a = d1.to_le_bytes();
    let b = d2.to_le_bytes();
    let c = d3.to_le_bytes();
    [a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d4[0], d4[1], d4[2], d4[3], d4[4], d4[5], d4[6], d4[7]]
}

/// CLSID_DragDropHelper: the shell's drag image helper, one object with
/// IDragSourceHelper(2) and IDropTargetHelper.
pub const CLSID_DRAG_DROP_HELPER: [u8; 16] = guid(0x4657_278A, 0x411B, 0x11D2, [0x83, 0x9A, 0x00, 0xC0, 0x4F, 0xD9, 0x18, 0xD0]);
const IID_IDRAGSOURCEHELPER: [u8; 16] = guid(0xDE5B_F786, 0x477A, 0x11D2, [0x83, 0x9D, 0x00, 0xC0, 0x4F, 0xD9, 0x18, 0xD0]);
const IID_IDRAGSOURCEHELPER2: [u8; 16] = guid(0x83E0_7D0D, 0x0C5F, 0x4163, [0xBF, 0x1A, 0x60, 0xB2, 0x74, 0x05, 0x1E, 0x40]);
const IID_IDROPTARGETHELPER: [u8; 16] = guid(0x4657_278B, 0x411B, 0x11D2, [0x83, 0x9A, 0x00, 0xC0, 0x4F, 0xD9, 0x18, 0xD0]);
const E_FAIL: u32 = 0x8000_4005;
const CLASS_E_NOAGGREGATION: u32 = 0x8004_0110;

/// IDragSourceHelper2's methods, then IDropTargetHelper's: the helper is
/// one object with a vtable pointer for each (the second right after the
/// first), and its reference count after them.
pub const HELPER_METHODS: &[&str] = &[
    "DragSrcHelper_QueryInterface",
    "DragSrcHelper_AddRef",
    "DragSrcHelper_Release",
    "DragSrcHelper_InitializeFromBitmap",
    "DragSrcHelper_InitializeFromWindow",
    "DragSrcHelper_SetFlags",
    "DropTgtHelper_QueryInterface",
    "DropTgtHelper_AddRef",
    "DropTgtHelper_Release",
    "DropTgtHelper_DragEnter",
    "DropTgtHelper_DragLeave",
    "DropTgtHelper_DragOver",
    "DropTgtHelper_Drop",
    "DropTgtHelper_Show",
];
const SOURCE_HELPER_COUNT: u32 = 6;

/// Their argument counts, `this` included.
pub fn helper_arg_count(name: &str) -> Option<usize> {
    let method = name.strip_prefix("DragSrcHelper_").or_else(|| name.strip_prefix("DropTgtHelper_"))?;
    Some(match method {
        "AddRef" | "Release" | "DragLeave" => 1,
        "SetFlags" | "Show" => 2,
        "QueryInterface" | "InitializeFromBitmap" | "DragOver" => 3,
        "InitializeFromWindow" | "Drop" => 4,
        "DragEnter" => 5,
        _ => return None,
    })
}

/// The drag images the source helper was given, by data object: shown
/// under the pointer while the data object is dragged.
#[derive(Default)]
struct DragImages(std::collections::HashMap<u32, std::sync::Arc<crate::win32::cursor::PointerImage>>);

/// IDragSourceHelper2::SetFlags' flags.
#[derive(Default)]
struct HelperFlags(u32);

const DSH_ALLOWDROPDESCRIPTIONTEXT: u32 = 1;

/// The data objects whose drags show drop descriptions (#710).
#[derive(Default)]
struct Describable(std::collections::HashSet<u32>);

/// The source helper was given an image for `data`: its drag shows drop
/// descriptions if the helper's flags let it.
fn describable(ctx: &ApiContext, data: u32) {
    let mut shared = ctx.shared.borrow_mut();
    if shared.ext.get_mut::<HelperFlags>().0 & DSH_ALLOWDROPDESCRIPTIONTEXT != 0 {
        shared.ext.get_mut::<Describable>().0.insert(data);
    }
}

/// The drag a target's data object `data` is of: the source's drag in
/// another program (a copy of its data object), or this program's own.
fn drag_session_of(ctx: &ApiContext, data: u32) -> Option<u64> {
    let live = ctx.shared.borrow_mut().ext.get_mut::<Snapshots>().objects.get(&data).map(|s| s.live);
    match live {
        Some(live) => live,
        None => {
            let me = ctx.shared.borrow().pid;
            with_asks(|asks| asks.live.iter().rev().find(|l| l.1 == me).map(|l| l.0))
        }
    }
}

/// The drag image of data object `data`, if the source helper was given
/// one for it.
pub fn drag_image_of(ctx: &ApiContext, data: u32) -> Option<std::sync::Arc<crate::win32::cursor::PointerImage>> {
    ctx.shared.borrow_mut().ext.get_mut::<DragImages>().0.get(&data).cloned()
}

/// CoCreateInstance(CLSID_DragDropHelper, outer, ..., iid, out): the
/// helper, as the interface `iid` (at that address) asks.
pub fn create_helper(ctx: &ApiContext, memory: &mut dyn GuestMemory, outer: u32, iid: u32, out: u32) -> u32 {
    let _ = memory.write_ptr(out, 0);
    if outer != 0 {
        return CLASS_E_NOAGGREGATION;
    }
    let size = memory.ptr_size();
    let count = HELPER_METHODS.len() as u32;
    let Some(block) = ctx.shared.borrow_mut().heap.alloc(2 * size + 8 + count * size) else { return E_OUTOFMEMORY };
    let vtables = block + 2 * size + 8;
    let _ = memory.write_ptr(block, u64::from(vtables));
    let _ = memory.write_ptr(block + size, u64::from(vtables + SOURCE_HELPER_COUNT * size));
    let _ = memory.write_u32(block + 2 * size, 0);
    for (index, name) in HELPER_METHODS.iter().enumerate() {
        let _ = memory.write_ptr(vtables + index as u32 * size, u64::from(ctx.builtin_proc(name)));
    }
    let hr = helper_method(ctx, memory, "DragSrcHelper_QueryInterface", &[block, iid, out]);
    if hr != S_OK {
        ctx.shared.borrow_mut().heap.free(block);
    }
    hr
}

/// Read a SHDRAGIMAGE at `at` { SIZE size; POINT offset; HBITMAP bitmap;
/// COLORREF key }: its image, the bitmap let go of (the helper owns it,
/// as Windows' does).
fn read_drag_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) -> Option<crate::win32::cursor::PointerImage> {
    let size = memory.ptr_size();
    let word = |memory: &mut dyn GuestMemory, offset: u32| memory.read_u32(at + offset).unwrap_or(0) as i32;
    let (width, height) = (word(memory, 0), word(memory, 4));
    let offset = (word(memory, 8), word(memory, 12));
    let bitmap = memory.read_ptr(at + 16).unwrap_or(0) as u32;
    let key = memory.read_u32(at + 16 + size).unwrap_or(0);
    let surface = crate::win32::gdi::bitmap_argb(ctx, memory, bitmap)?;
    let (width, height) = (width.min(surface.width), height.min(surface.height));
    let pixels: Vec<u32> = (0..height).flat_map(|y| surface.pixels[(y * surface.width) as usize..][..width as usize].iter().copied()).collect();
    // COLORREF is 0x00BBGGRR; the pixels 0x00RRGGBB.
    let key = (key & 0xFF) << 16 | (key & 0xFF00) | (key >> 16 & 0xFF);
    let image = crate::win32::cursor::PointerImage::drag_image(width, height, &pixels, surface.alpha && surface.bits_per_pixel == 32, key, offset);
    if image.is_some() {
        let _ = crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", crate::kernel::pe::ImportName::named("DeleteObject"), &[bitmap], 0);
    }
    image
}

/// A method of the drag image helper, `args[0]` the interface it was
/// called through.
pub fn helper_method(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let size = memory.ptr_size();
    let target_side = name.starts_with("DropTgtHelper_");
    let this = if target_side { args[0].wrapping_sub(size) } else { args[0] };
    let refs_at = this + 2 * size;
    let method = name.split_once('_').map_or(name, |(_, m)| m);
    match method {
        "QueryInterface" => {
            let iid = memory.read_bytes(args[1], 16).unwrap_or_default();
            let found = if iid == IID_IUNKNOWN || iid == IID_IDRAGSOURCEHELPER || iid == IID_IDRAGSOURCEHELPER2 {
                Some(this)
            } else if iid == IID_IDROPTARGETHELPER {
                Some(this + size)
            } else {
                None
            };
            if args[2] != 0 {
                let _ = memory.write_ptr(args[2], u64::from(found.unwrap_or(0)));
            }
            match found {
                Some(_) => {
                    let refs = memory.read_u32(refs_at).unwrap_or(0) + 1;
                    let _ = memory.write_u32(refs_at, refs);
                    S_OK
                }
                None => E_NOINTERFACE,
            }
        }
        "AddRef" => {
            let refs = memory.read_u32(refs_at).unwrap_or(0) + 1;
            let _ = memory.write_u32(refs_at, refs);
            refs
        }
        "Release" => {
            let refs = memory.read_u32(refs_at).unwrap_or(1).saturating_sub(1);
            let _ = memory.write_u32(refs_at, refs);
            if refs == 0 {
                ctx.shared.borrow_mut().heap.free(this);
            }
            refs
        }
        // InitializeFromBitmap(SHDRAGIMAGE*, data object): the image is
        // the data object's, shown under the pointer while it is dragged.
        "InitializeFromBitmap" => {
            if args[1] == 0 || args[2] == 0 {
                return E_INVALIDARG;
            }
            let Some(image) = read_drag_image(ctx, memory, args[1]) else { return E_FAIL };
            if trace() {
                let see_through = image.pixels.iter().filter(|p| *p >> 24 != 0xFF).count();
                eprintln!("[dragdrop] drag image {}x{} at {:?} for {:#x}, {see_through} pixels not opaque, the middle one {:#010x}", image.width, image.height, image.hot, args[2], image.pixels[image.pixels.len() / 2]);
            }
            ctx.shared.borrow_mut().ext.get_mut::<DragImages>().0.insert(args[2], std::sync::Arc::new(image));
            describable(ctx, args[2]);
            S_OK
        }
        // InitializeFromWindow(window, &point, data object): the window
        // draws its image when sent DI_GETDRAGIMAGE ("ShellGetDragImage")
        // with a SHDRAGIMAGE to fill.
        "InitializeFromWindow" => {
            if args[1] == 0 || args[3] == 0 || !crate::win32::user::is_window(ctx, args[1]) {
                return E_FAIL;
            }
            let message = crate::win32::xmsg::format_number(&mut ctx.shared.borrow_mut().gui.atoms, "ShellGetDragImage");
            let Some(info) = ctx.shared.borrow_mut().heap.alloc(32) else { return E_OUTOFMEMORY };
            let _ = memory.write_bytes(info, &[0; 32]);
            let answered = crate::win32::user::send(ctx, memory, args[1], message, 0, info) != 0;
            let image = if answered { read_drag_image(ctx, memory, info) } else { None };
            ctx.shared.borrow_mut().heap.free(info);
            // A window that draws none: the default image of what is
            // dragged (#710).
            let image = image.or_else(|| default_image(&clipboard::read_object(ctx, memory, args[3])));
            match image {
                Some(image) => {
                    ctx.shared.borrow_mut().ext.get_mut::<DragImages>().0.insert(args[3], std::sync::Arc::new(image));
                    describable(ctx, args[3]);
                    S_OK
                }
                None => E_FAIL,
            }
        }
        // SetFlags(DSH_ALLOWDROPDESCRIPTIONTEXT): the drags of the data
        // objects it is given images for next show the drop descriptions
        // their targets set (#710).
        "SetFlags" => {
            if trace() {
                eprintln!("[dragdrop] the source helper's flags {:#x}", args[1]);
            }
            ctx.shared.borrow_mut().ext.get_mut::<HelperFlags>().0 = args[1];
            S_OK
        }
        // The target's side: the image is drawn by the dragging program
        // wherever the pointer is, so a target has nothing to do but hide
        // it while it draws (Show(FALSE)) and show it again. Its DragEnter
        // (window, data object, point, effect) asks for an image: a drag
        // whose source gave none shows the default one (#710).
        "DragEnter" => {
            if let Some(session) = drag_session_of(ctx, args[2]) {
                want_image(session);
            }
            S_OK
        }
        "DragLeave" | "DragOver" | "Drop" => S_OK,
        "Show" => {
            let shared = ctx.shared.borrow();
            if shared.gui.shown.in_drag() {
                shared.gui.shown.show_drag_image(args[1] != 0);
            }
            S_OK
        }
        _ => E_NOINTERFACE,
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    #[derive(Default)]
    struct Bytes(std::collections::BTreeMap<u32, u8>, u32);

    impl GuestMemory for Bytes {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            self.1
        }
    }

    type Code = Box<dyn FnMut(&mut Bytes, u64, &[u64]) -> u64>;

    /// A process's memory whose guest code is `code` (COM methods by
    /// address).
    struct Guest {
        bytes: Bytes,
        code: Code,
        /// A desktop is there (the drag loop's timer runs).
        host: bool,
        /// What runs while the program waits (the desktop meanwhile).
        on_pump: Option<Box<dyn FnMut()>>,
    }

    impl GuestMemory for Guest {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.bytes.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.bytes.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.bytes.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.bytes.1
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            Some((self.code)(&mut self.bytes, u64::from(func), &wide) as u32)
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            Some((self.code)(&mut self.bytes, func, args))
        }
        fn has_host(&self) -> bool {
            self.host
        }
        fn pump(&mut self, _block: bool) {
            if let Some(f) = self.on_pump.as_mut() {
                f();
            }
        }
    }

    // The objects: an IDropSource, an IDropTarget and an IDataObject, each
    // with its vtable after it; method i of each at BASE + i.
    const SOURCE: u32 = 0x5000;
    const TARGET: u32 = 0x6000;
    const DATA: u32 = 0x7000;
    const ENUM: u32 = 0x7800;
    const STREAM: u32 = 0x7C00;
    const SOURCE_CODE: u64 = 0x9000;
    const TARGET_CODE: u64 = 0x9100;
    const DATA_CODE: u64 = 0x9200;
    const ENUM_CODE: u64 = 0x9300;
    const STREAM_CODE: u64 = 0x9400;

    fn objects(memory: &mut dyn GuestMemory) {
        let size = memory.ptr_size();
        for (object, base) in [(SOURCE, SOURCE_CODE), (TARGET, TARGET_CODE), (DATA, DATA_CODE), (ENUM, ENUM_CODE), (STREAM, STREAM_CODE)] {
            memory.write_ptr(object, u64::from(object + 0x40)).unwrap();
            for index in 0..12 {
                memory.write_ptr(object + 0x40 + size * index, base + u64::from(index)).unwrap();
            }
        }
    }

    /// A process with a 100 x 100 window 0x40 at (0, 0) whose input is
    /// `input` (no script, no host), the pointer at (50, 50) with the left
    /// button down.
    fn process(input: &[RawInput]) -> ApiContext {
        // (No desktop: what an earlier test on this thread published goes.)
        with_screen(|s| *s = None);
        take_shell_drops();
        // OTW's own COM methods at addresses of their own.
        let builtin = DATA_METHODS.iter().enumerate().map(|(i, name)| (name.to_string(), 0x7F00_0000 + 0x10 * i as u32)).collect();
        let ctx = ApiContext { builtin: Rc::new(builtin), ..ApiContext::default() };
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x40, x: 0, y: 0, width: 100, height: 100, visible: true, ..Default::default() });
            shared.gui.script = Some(Default::default());
            shared.gui.cursor = (50, 50);
            shared.gui.keys[0x01] = 0x80;
            for event in input {
                shared.gui.push_input(*event);
            }
        }
        ctx
    }

    /// What the guest objects were called, in order: (method, the effect
    /// given or asked about).
    type Log = Rc<RefCell<Vec<(&'static str, u32)>>>;

    /// The guest code: the source answers QueryContinueDrag from `answers`
    /// (S_OK once they run out) and GiveFeedback with the default
    /// cursors; the target sets each method's effect from `sets` and Drop
    /// returns `drop_result`. The data object offers `files` (CF_HDROP) if
    /// given.
    fn guest(ptr: u32, log: &Log, answers: Vec<u32>, sets: u32, drop_result: u32, files: Option<Vec<u8>>, handle: u32) -> Guest {
        let offered = files.map(|block| vec![(CF_HDROP, block)]).unwrap_or_default();
        let handles = vec![handle; offered.len()];
        guest_offering(ptr, log, answers, sets, drop_result, offered, Vec::new(), handles)
    }

    /// Global memory of the process for each of `offered`'s formats.
    fn globals(ctx: &ApiContext, offered: &[(u32, Vec<u8>)]) -> Vec<u32> {
        offered.iter().map(|(_, b)| ctx.shared.borrow_mut().heap.alloc(b.len().max(1) as u32).unwrap()).collect()
    }

    /// As [`guest`], the data object offering `offered` (format id, its
    /// bytes, each in its global memory of `handles`) and, for
    /// FileContents (lindex i), a stream of `streams[i]` read 5 bytes at
    /// a time.
    #[allow(clippy::too_many_arguments)]
    fn guest_offering(ptr: u32, log: &Log, answers: Vec<u32>, sets: u32, drop_result: u32, offered: Vec<(u32, Vec<u8>)>, streams: Vec<Vec<u8>>, handles: Vec<u32>) -> Guest {
        let log = log.clone();
        let mut answers = answers.into_iter();
        let x64 = ptr == 8;
        let layout = OleLayout { x64 };
        let mut enumerated = 0;
        let mut reading: (Vec<u8>, usize) = (Vec::new(), 0);
        let mut memory = Guest {
            host: false,
            on_pump: None,
            bytes: Bytes(Default::default(), ptr),
            code: Box::new(move |bytes, func, args| {
                let effect_at = |args: &[u64], index: usize| args[index] as u32;
                match func {
                    // IUnknown of each.
                    f if f & 0xFF <= 2 => 1,
                    // IDropSource::QueryContinueDrag(escape, keys).
                    0x9003 => {
                        log.borrow_mut().push(("QueryContinueDrag", args[2] as u32));
                        answers.next().unwrap_or(S_OK) as u64
                    }
                    0x9004 => {
                        log.borrow_mut().push(("GiveFeedback", args[1] as u32));
                        DRAGDROP_S_USEDEFAULTCURSORS as u64
                    }
                    // IDropTarget: DragEnter(data, keys, pt, &effect),
                    // DragOver(keys, pt, &effect), DragLeave, Drop.
                    0x9103 | 0x9104 | 0x9106 => {
                        let name = match func {
                            0x9103 => "DragEnter",
                            0x9104 => "DragOver",
                            _ => "Drop",
                        };
                        // (A 64-bit POINTL is one argument.)
                        let at = match (func, x64) {
                            (0x9104, true) => 3,
                            (0x9104, false) => 4,
                            (_, true) => 4,
                            (_, false) => 5,
                        };
                        let cell = effect_at(args, at);
                        let given = bytes.read_u32(cell).unwrap();
                        log.borrow_mut().push((name, given));
                        bytes.write_u32(cell, sets);
                        if func == 0x9106 {
                            return drop_result as u64;
                        }
                        0
                    }
                    0x9105 => {
                        log.borrow_mut().push(("DragLeave", 0));
                        0
                    }
                    // IDataObject::GetData(format, medium): FileContents
                    // as a stream (lindex the file), the others in global
                    // memory.
                    0x9203 => {
                        let (cf, tymed) = layout.read_formatetc(bytes, args[1] as u32);
                        let lindex = read_lindex(layout, bytes, args[1] as u32);
                        match offered.iter().position(|(f, _)| *f == cf) {
                            Some(_) if !streams.is_empty() && tymed & TYMED_ISTREAM != 0 && lindex >= 0 => {
                                let Some(content) = streams.get(lindex as usize) else { return DV_E_FORMATETC as u64 };
                                log.borrow_mut().push(("FileContents", lindex as u32));
                                reading = (content.clone(), 0);
                                layout.write_medium(bytes, args[2] as u32, TYMED_ISTREAM, STREAM);
                                0
                            }
                            Some(index) => {
                                let at = handles[index];
                                bytes.write_bytes(at, &offered[index].1);
                                layout.write_medium(bytes, args[2] as u32, 1, at);
                                0
                            }
                            None => DV_E_FORMATETC as u64,
                        }
                    }
                    // QueryGetData(format).
                    0x9205 => {
                        let (cf, _) = layout.read_formatetc(bytes, args[1] as u32);
                        if offered.iter().any(|(f, _)| *f == cf) { 0 } else { DV_E_FORMATETC as u64 }
                    }
                    // IStream::Read(buffer, count, &read).
                    0x9403 => {
                        let (content, at) = &mut reading;
                        let n = (args[2] as usize).min(5).min(content.len() - *at);
                        bytes.write_bytes(args[1] as u32, &content[*at..*at + n]);
                        *at += n;
                        if args[3] != 0 {
                            bytes.write_u32(args[3] as u32, n as u32);
                        }
                        if n == 0 { 1 } else { 0 }
                    }
                    // EnumFormatEtc(direction, &enumerator).
                    0x9208 => {
                        bytes.write_ptr(args[2] as u32, u64::from(ENUM));
                        0
                    }
                    // IEnumFORMATETC::Next(1, format, &fetched): each
                    // format offered once (FileContents as a stream).
                    0x9303 => {
                        let Some((cf, _)) = offered.get(enumerated) else {
                            bytes.write_u32(args[3] as u32, 0);
                            return 1;
                        };
                        enumerated += 1;
                        let tymed = if streams.is_empty() { 1 } else { 1 | TYMED_ISTREAM };
                        bytes.write_bytes(args[2] as u32, &layout.formatetc(*cf, tymed));
                        bytes.write_u32(args[3] as u32, 1);
                        0
                    }
                    _ => 0x8000_4001,
                }
            }),
        };
        objects(&mut memory);
        memory
    }

    fn moves(n: usize) -> Vec<RawInput> {
        (0..n).map(|i| RawInput::Move { x: 50 + i as i32, y: 50 }).collect()
    }

    fn calls(log: &Log) -> Vec<(&'static str, u32)> {
        log.borrow().clone()
    }

    /// DoDragDrop over window 0x40 with the target registered: its result
    /// and effect.
    fn drag(ctx: &ApiContext, memory: &mut Guest, allowed: u32) -> (u32, u32) {
        assert_eq!(register(ctx, memory, 0x40, TARGET), S_OK);
        let result = do_drag_drop(ctx, memory, DATA, Some(SOURCE), allowed, 0x400);
        (result, memory.read_u32(0x400).unwrap())
    }

    const COPY: u32 = DROPEFFECT_COPY;
    const MOVE: u32 = DROPEFFECT_MOVE;

    #[test]
    fn a_drop_at_once_enters_then_drops_as_ole32s_tests_expect() {
        // Wine's ole32 dragdrop tests, sequence 1: the first
        // QueryContinueDrag drops; the target's Drop result comes back.
        let log = Log::default();
        let ctx = process(&[]);
        let mut memory = guest(4, &log, vec![DRAGDROP_S_DROP], COPY, 0xBEEF_BEEF, None, 0);
        assert_eq!(drag(&ctx, &mut memory, COPY), (0xBEEF_BEEF, COPY));
        assert_eq!(calls(&log), [("QueryContinueDrag", MK_LBUTTON), ("DragEnter", COPY), ("GiveFeedback", COPY), ("Drop", COPY)]);
        // As above, no effects allowed: nothing dropped, the target left.
        let log = Log::default();
        let ctx = process(&[]);
        let mut memory = guest(4, &log, vec![DRAGDROP_S_DROP], COPY, 0, None, 0);
        assert_eq!(drag(&ctx, &mut memory, 0), (DRAGDROP_S_DROP, 0));
        assert_eq!(calls(&log), [("QueryContinueDrag", MK_LBUTTON), ("DragEnter", 0), ("GiveFeedback", 0), ("DragLeave", 0)]);
    }

    #[test]
    fn a_drag_goes_over_the_target_until_the_source_drops() {
        // Sequence 4: two rounds of S_OK (an input between each), then a
        // drop.
        let log = Log::default();
        let ctx = process(&moves(2));
        let mut memory = guest(4, &log, vec![S_OK, S_OK, DRAGDROP_S_DROP], COPY, S_OK, None, 0);
        assert_eq!(drag(&ctx, &mut memory, COPY | MOVE), (DRAGDROP_S_DROP, COPY));
        assert_eq!(
            calls(&log),
            [
                ("QueryContinueDrag", MK_LBUTTON),
                ("DragEnter", COPY | MOVE),
                ("GiveFeedback", COPY),
                ("DragOver", COPY | MOVE),
                ("GiveFeedback", COPY),
                ("QueryContinueDrag", MK_LBUTTON),
                ("DragOver", COPY | MOVE),
                ("GiveFeedback", COPY),
                ("QueryContinueDrag", MK_LBUTTON),
                ("Drop", COPY | MOVE),
            ]
        );
        // While it went on the pointer was OLE's copy cursor; it is the
        // program's own again after.
        assert_eq!(ctx.shared.borrow().gui.shown.cursor(), Shape::Arrow);
        assert!(!ctx.shared.borrow().gui.shown.in_drag());
    }

    #[test]
    fn a_cancelled_or_failed_drag_leaves_the_target() {
        for (answer, result) in [(DRAGDROP_S_CANCEL, DRAGDROP_S_CANCEL), (0x8000_4005, 0x8000_4005)] {
            let log = Log::default();
            let ctx = process(&moves(2));
            let mut memory = guest(4, &log, vec![S_OK, S_OK, answer], COPY, S_OK, None, 0);
            assert_eq!(drag(&ctx, &mut memory, COPY | MOVE), (result, 0));
            let names: Vec<&str> = calls(&log).iter().map(|c| c.0).collect();
            assert_eq!(names[names.len() - 2..], ["QueryContinueDrag", "DragLeave"]);
            assert!(!names.contains(&"Drop"));
        }
        // Cancelled at once: nothing more.
        let log = Log::default();
        let ctx = process(&[]);
        let mut memory = guest(4, &log, vec![DRAGDROP_S_CANCEL], COPY, S_OK, None, 0);
        assert_eq!(drag(&ctx, &mut memory, COPY | MOVE), (DRAGDROP_S_CANCEL, 0));
        assert_eq!(calls(&log), [("QueryContinueDrag", MK_LBUTTON)]);
    }

    #[test]
    fn esc_and_the_released_button_reach_the_source() {
        // The source sees Esc pressed, and the key state without the
        // button once it is let go.
        let log = Log::default();
        let ctx = process(&[RawInput::Key { vk: 0x10, down: true, ch: None, origin: None, given: None }, RawInput::Key { vk: 0x1B, down: true, ch: None, origin: None, given: None }]);
        let mut memory = guest(4, &log, vec![S_OK, S_OK, DRAGDROP_S_CANCEL], COPY, S_OK, None, 0);
        drag(&ctx, &mut memory, COPY);
        let asked: Vec<u32> = calls(&log).iter().filter(|c| c.0 == "QueryContinueDrag").map(|c| c.1).collect();
        assert_eq!(asked, [MK_LBUTTON, MK_LBUTTON | MK_SHIFT, MK_LBUTTON | MK_SHIFT]);
        let log = Log::default();
        let ctx = process(&[RawInput::Button { x: 60, y: 60, button: 0, down: false }]);
        let mut memory = guest(4, &log, vec![S_OK, DRAGDROP_S_DROP], COPY, S_OK, None, 0);
        drag(&ctx, &mut memory, COPY);
        let asked: Vec<u32> = calls(&log).iter().filter(|c| c.0 == "QueryContinueDrag").map(|c| c.1).collect();
        assert_eq!(asked, [MK_LBUTTON, 0]);
    }

    #[test]
    fn a_64_bit_target_gets_its_point_in_one_register() {
        let log = Log::default();
        let ctx = process(&[]);
        let seen = Rc::new(RefCell::new(None));
        let mut memory = guest(8, &log, vec![DRAGDROP_S_DROP], COPY, S_OK, None, 0);
        let inner = std::mem::replace(&mut memory.code, Box::new(|_, _, _| 0));
        let seen2 = seen.clone();
        let mut inner = inner;
        memory.code = Box::new(move |bytes, func, args| {
            if func == 0x9103 {
                *seen2.borrow_mut() = Some(args[3]);
            }
            inner(bytes, func, args)
        });
        assert_eq!(drag(&ctx, &mut memory, COPY), (DRAGDROP_S_DROP, COPY));
        assert_eq!(*seen.borrow(), Some(50 | (50 << 32)), "POINTL {{ 50, 50 }} packed");
    }

    /// What Qt 6's editor does when text is dragged inside it (NotepadNext,
    /// 64-bit, #516): its source goes on (S_OK) while the button is held
    /// and drops when QueryContinueDrag's keys come without it; its own
    /// window's target answers each call with a move. DoDragDrop's effect
    /// is then the move, by which Qt takes the text out of where it was.
    #[test]
    fn a_64_bit_program_dragging_inside_its_own_window_is_told_its_target_moved() {
        let log = Log::default();
        let ctx = process(&[RawInput::Move { x: 56, y: 50 }, RawInput::Move { x: 70, y: 51 }, RawInput::Button { x: 70, y: 51, button: 0, down: false }]);
        let mut memory = guest(8, &log, vec![S_OK, S_OK, S_OK, DRAGDROP_S_DROP], MOVE, S_OK, None, 0);
        assert_eq!(drag(&ctx, &mut memory, COPY | MOVE), (DRAGDROP_S_DROP, MOVE));
        assert_eq!(
            calls(&log),
            [
                ("QueryContinueDrag", MK_LBUTTON),
                ("DragEnter", COPY | MOVE),
                ("GiveFeedback", MOVE),
                ("DragOver", COPY | MOVE),
                ("GiveFeedback", MOVE),
                ("QueryContinueDrag", MK_LBUTTON),
                ("DragOver", COPY | MOVE),
                ("GiveFeedback", MOVE),
                ("QueryContinueDrag", MK_LBUTTON),
                ("DragOver", COPY | MOVE),
                ("GiveFeedback", MOVE),
                // The button let go: the source drops.
                ("QueryContinueDrag", 0),
                ("Drop", COPY | MOVE),
            ]
        );
        assert!(!ctx.shared.borrow().gui.shown.in_drag());
    }

    #[test]
    fn a_window_that_takes_files_the_old_way_gets_them_dropped() {
        // No drop target, DragAcceptFiles: a drag carrying CF_HDROP is a
        // copy, and the drop is WM_DROPFILES with the files.
        let log = Log::default();
        let ctx = process(&[]);
        clipboard::drag_accept_files(&ctx, 0x40, true);
        let handle = ctx.shared.borrow_mut().heap.alloc(256).unwrap();
        let block = clipboard::dropfiles(&["C:\\a.txt"], (0, 0), true);
        let mut memory = guest(4, &log, vec![DRAGDROP_S_DROP], COPY, S_OK, Some(block), handle);
        let result = do_drag_drop(&ctx, &mut memory, DATA, Some(SOURCE), COPY | MOVE, 0x400);
        assert_eq!((result, memory.read_u32(0x400).unwrap()), (DRAGDROP_S_DROP, COPY));
        let posted = ctx.shared.borrow().gui.posted.iter().find(|m| m.message == clipboard::WM_DROPFILES).map(|m| (m.hwnd, m.wparam));
        let (hwnd, drop) = posted.expect("WM_DROPFILES");
        assert_eq!(hwnd, 0x40);
        assert_eq!(clipboard::drag_query_file(&ctx, &mut memory, drop, u32::MAX, 0, 0, true), 1);
        assert_eq!(clipboard::drag_query_point(&ctx, &mut memory, drop, 0x500), 1);
        assert_eq!(memory.read_bytes(0x500, 8).unwrap(), [50, 0, 0, 0, 50, 0, 0, 0]);
        // Without files to drop: no target.
        let log = Log::default();
        let ctx = process(&[]);
        clipboard::drag_accept_files(&ctx, 0x40, true);
        let mut memory = guest(4, &log, vec![DRAGDROP_S_DROP], COPY, S_OK, None, 0);
        assert_eq!(do_drag_drop(&ctx, &mut memory, DATA, Some(SOURCE), COPY, 0x400), DRAGDROP_S_DROP);
        assert_eq!(memory.read_u32(0x400), Some(0));
        assert_eq!(calls(&log), [("QueryContinueDrag", MK_LBUTTON), ("GiveFeedback", 0)]);
    }

    #[test]
    fn a_child_window_is_dropped_on_through_its_parents_target() {
        let log = Log::default();
        let ctx = process(&[]);
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, parent: 0x40, style: crate::win32::user::WS_CHILD, x: 10, y: 10, width: 80, height: 80, visible: true, ..Default::default() });
        assert_eq!(local_at(&ctx, None, (50, 50), false), (0x20, Local::None));
        let mut memory = guest(4, &log, vec![DRAGDROP_S_DROP], COPY, S_OK, None, 0);
        assert_eq!(drag(&ctx, &mut memory, COPY), (DRAGDROP_S_DROP, COPY));
        assert_eq!(local_at(&ctx, None, (50, 50), false), (0x20, Local::Ole { hwnd: 0x40, target: TARGET }));
        assert!(calls(&log).iter().any(|c| c.0 == "Drop"));
        // Off every window: no target at all.
        assert_eq!(local_at(&ctx, None, (500, 500), false), (0, Local::None));
    }

    #[test]
    fn the_shells_effect_follows_explorers_keys() {
        let all = COPY | MOVE | DROPEFFECT_LINK;
        assert_eq!(shell_effect(0, all), MOVE);
        assert_eq!(shell_effect(MK_CONTROL, all), COPY);
        assert_eq!(shell_effect(MK_SHIFT, all), MOVE);
        assert_eq!(shell_effect(MK_CONTROL | MK_SHIFT, all), DROPEFFECT_LINK);
        assert_eq!(shell_effect(MK_ALT, all), DROPEFFECT_LINK);
        // What the source allows: copy when it cannot be moved; a key
        // asking for what it does not allow, nothing.
        assert_eq!(shell_effect(0, COPY), COPY);
        assert_eq!(shell_effect(MK_SHIFT, COPY), 0);
        assert_eq!(shell_effect(0, 0), 0);
        assert_eq!(cursor_for(COPY | MOVE), Shape::DragMove);
        assert_eq!(cursor_for(COPY | DROPEFFECT_LINK), Shape::DragCopy);
        assert_eq!(cursor_for(DROPEFFECT_LINK), Shape::DragLink);
        assert_eq!(cursor_for(0), Shape::No);
        for shape in [Shape::DragMove, Shape::DragCopy, Shape::DragLink] {
            assert_eq!(Shape::of_handle(shape.handle()), shape);
            assert!(shape.image().is_some());
        }
        let mut keys = vec![0u8; 256];
        keys[0x01] = 0x80;
        keys[0x11] = 0x80;
        keys[0x12] = 0x81;
        assert_eq!(key_state(&keys), MK_LBUTTON | MK_CONTROL | MK_ALT);
    }

    #[test]
    fn a_payload_crosses_processes_whole() {
        let payload = Payload {
            session: 7,
            at: (-3, 900),
            keys: MK_LBUTTON | MK_CONTROL,
            allowed: COPY | MOVE,
            entries: vec![(ClipFormat::Standard(13), vec![b'h', 0, b'i', 0, 0, 0]), (ClipFormat::Named("HTML Format".into()), b"<b>".to_vec())],
        };
        assert_eq!(Payload::decode(&payload.encode()), Some(payload.clone()));
        assert_eq!(Payload::decode(&payload.encode()[..20]), None, "cut short");
        assert!(is_drag_message(DRAG_ENTER) && is_drag_message(DROP_FILES) && !is_drag_message(0x0233));
    }

    fn view(pid: u32, windows: &[(u32, Rect)]) -> View {
        let mut gui = crate::win32::GuiState::default();
        for &(hwnd, r) in windows {
            gui.windows.push(crate::win32::GuestWindow { hwnd, x: r.left, y: r.top, width: r.width(), height: r.height(), visible: true, ..Default::default() });
        }
        let mut view = View::of(&gui, false);
        view.pid = pid;
        view
    }

    #[test]
    fn what_is_under_the_pointer_comes_from_the_desktops_screen() {
        let screen = Screen {
            // Program 1 behind program 2, which has two windows.
            views: vec![view(1, &[(0x40, Rect::new(0, 0, 300, 300))]), view(2, &[(0x20, Rect::new(100, 100, 200, 200)), (0x30, Rect::new(150, 150, 250, 250))])],
            shell: ShellPlaces {
                over: vec![(Rect::new(0, 700, 1000, 730), false), (Rect::new(250, 0, 400, 50), true)],
                under: vec![(Rect::new(500, 0, 700, 300), true)],
                desktop: true,
            },
        };
        assert_eq!(locate(&screen, 50, 50), Over::Program { pid: 1, hwnd: 0x40 });
        assert_eq!(locate(&screen, 120, 120), Over::Program { pid: 2, hwnd: 0x20 });
        assert_eq!(locate(&screen, 160, 160), Over::Program { pid: 2, hwnd: 0x30 });
        assert_eq!(locate(&screen, 260, 20), Over::Shell, "the folder window in front");
        assert_eq!(locate(&screen, 10, 710), Over::Nothing, "the taskbar");
        assert_eq!(locate(&screen, 600, 100), Over::Shell, "the folder window behind, no program over it");
        assert_eq!(locate(&screen, 900, 500), Over::Shell, "the desktop");
        let screen = Screen { shell: ShellPlaces { desktop: false, ..screen.shell.clone() }, ..screen };
        assert_eq!(locate(&screen, 900, 500), Over::Nothing);
    }

    #[test]
    fn files_dragged_onto_the_shell_are_handed_to_it() {
        // A program's drag of files over the desktop: the shell's effect,
        // and on the drop the files go to the desktop's queue.
        let log = Log::default();
        let ctx = process(&moves(1));
        publish_screen(Screen { views: Vec::new(), shell: ShellPlaces { desktop: true, ..Default::default() } });
        let handle = ctx.shared.borrow_mut().heap.alloc(256).unwrap();
        let block = clipboard::dropfiles(&["C:\\a.txt"], (0, 0), true);
        let mut memory = guest(4, &log, vec![S_OK, DRAGDROP_S_DROP], COPY, S_OK, Some(block), handle);
        let result = do_drag_drop(&ctx, &mut memory, DATA, Some(SOURCE), COPY | MOVE, 0x400);
        assert_eq!((result, memory.read_u32(0x400).unwrap()), (DRAGDROP_S_DROP, MOVE));
        let drops = take_shell_drops();
        assert_eq!(drops.len(), 1);
        assert_eq!((drops[0].at, drops[0].effect), ((50, 50), MOVE));
        assert_eq!(files_of(&drops[0].entries), ["C:\\a.txt"]);
        // The source heard the move it would be.
        assert!(calls(&log).contains(&("GiveFeedback", MOVE)));
        // Nothing the shell takes (a format of the program's own): no drop.
        let log = Log::default();
        let ctx = process(&[]);
        publish_screen(Screen { views: Vec::new(), shell: ShellPlaces { desktop: true, ..Default::default() } });
        let own = clipboard::id_of(&ctx, &ClipFormat::Named("application/x-qt-image".into()));
        let offered = vec![(own, b"x".to_vec())];
        let handles = globals(&ctx, &offered);
        let mut memory = guest_offering(4, &log, vec![DRAGDROP_S_DROP], COPY, S_OK, offered, Vec::new(), handles);
        assert_eq!(do_drag_drop(&ctx, &mut memory, DATA, Some(SOURCE), COPY | MOVE, 0x400), DRAGDROP_S_DROP);
        assert_eq!(memory.read_u32(0x400), Some(0));
        assert!(take_shell_drops().is_empty());
    }

    #[test]
    fn another_programs_drag_runs_this_ones_target_with_a_copy_of_the_data() {
        // The target's side: DRAG_ENTER with what the source offers, OVER,
        // DROP; its target gets a data object answering with the copy.
        let log = Log::default();
        let ctx = process(&[]);
        let mut memory = guest(4, &log, vec![], COPY, S_OK, None, 0);
        assert_eq!(register(&ctx, &mut memory, 0x40, TARGET), S_OK);
        let text: Vec<u8> = "hi".encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
        let message = |memory: &mut Guest, message: u32, payload: &Payload| {
            let bytes = payload.encode();
            memory.write_bytes(0x3000, &bytes).unwrap();
            serve(&ctx, memory, 0x40, message, bytes.len() as u32, 0x3000)
        };
        let enter = Payload { session: 9, at: (40, 40), keys: MK_LBUTTON, allowed: COPY | MOVE, entries: vec![(ClipFormat::Standard(13), text)] };
        assert_eq!(message(&mut memory, DRAG_ENTER, &enter), COPY);
        let object = ctx.shared.borrow_mut().ext.get_mut::<Served>().object;
        assert_ne!(object, 0);
        // Its vtable: IDataObject's twelve methods, each one OTW's (Qt's
        // drop target called past an empty one and crashed at 0x1).
        let vtable = memory.read_u32(object).unwrap();
        let slots: Vec<u32> = (0..12).map(|i| memory.read_u32(vtable + 4 * i).unwrap()).collect();
        let names: Vec<u32> = DATA_METHODS.iter().map(|name| ctx.builtin_proc(name)).collect();
        assert!(names.iter().all(|&n| n != 0));
        assert_eq!(slots, names);
        // The copy answers as the source would, CF_TEXT made from Unicode.
        memory.write_bytes(0x3800, &OleLayout { x64: false }.formatetc(1, 1)).unwrap();
        assert_eq!(data_method(&ctx, &mut memory, "GetData", &[object, 0x3800, 0x3900]), S_OK);
        let handle = memory.read_u32(0x3904).unwrap();
        assert_eq!(memory.read_bytes(handle, 3).unwrap(), b"hi\0");
        memory.write_bytes(0x3800, &OleLayout { x64: false }.formatetc(CF_HDROP, 1)).unwrap();
        assert_eq!(data_method(&ctx, &mut memory, "QueryGetData", &[object, 0x3800]), DV_E_FORMATETC);
        let over = Payload { entries: Vec::new(), at: (45, 45), ..enter.clone() };
        assert_eq!(message(&mut memory, DRAG_OVER, &over), COPY);
        assert_eq!(message(&mut memory, DRAG_OVER, &Payload { session: 8, ..over.clone() }), NO_TARGET, "another drag");
        assert_eq!(message(&mut memory, DRAG_DROP, &over), COPY);
        assert_eq!(calls(&log).iter().map(|c| c.0).collect::<Vec<_>>(), ["DragEnter", "DragOver", "Drop"]);
        assert_eq!(ctx.shared.borrow_mut().ext.get_mut::<Served>().object, 0, "let go of");
        // Off its windows: no target.
        assert_eq!(message(&mut memory, DRAG_ENTER, &Payload { at: (500, 500), ..enter }), NO_TARGET);
    }

    #[test]
    fn the_shells_files_dropped_on_an_old_style_window_arrive_as_wm_dropfiles() {
        let ctx = process(&[]);
        ctx.shared.borrow_mut().gui.windows.iter_mut().find(|w| w.hwnd == 0x40).unwrap().x = 100;
        clipboard::drag_accept_files(&ctx, 0x40, true);
        let mut memory = Bytes(Default::default(), 4);
        let payload = Payload { session: 0, at: (130, 20), keys: 0, allowed: COPY | MOVE, entries: file_entries(&["C:\\My Documents\\Zażółć.txt"]) }.encode();
        memory.write_bytes(0x3000, &payload).unwrap();
        assert_eq!(serve(&ctx, &mut memory, 0x40, DROP_FILES, payload.len() as u32, 0x3000), COPY);
        let drop = ctx.shared.borrow().gui.posted.iter().find(|m| m.message == clipboard::WM_DROPFILES).map(|m| m.wparam).expect("WM_DROPFILES");
        let size = ctx.shared.borrow().heap.size_of(drop).unwrap();
        let (names, point) = clipboard::dropped_files(&memory.read_bytes(drop, size as usize).unwrap());
        assert_eq!(String::from_utf16_lossy(&names[0]), "C:\\My Documents\\Zażółć.txt");
        assert_eq!(point, (30, 20), "in its client area");
    }

    /// The formats Firefox 146 offered for its logo dragged in a VM
    /// (#662): its picture, the file it makes for it (CF_HDROP), and the
    /// same as a file that is not on a disk.
    fn firefox_picture(ctx: &ApiContext, with_file: bool) -> Vec<(ClipFormat, Vec<u8>)> {
        let png = Virtual { name: "logo.png".into(), dir: false, size: Some(9), written: None };
        let mut entries = vec![
            (ClipFormat::Named("text/x-moz-url".into()), "about:logo".encode_utf16().flat_map(u16::to_le_bytes).collect()),
            (ClipFormat::Named(FILE_DESCRIPTOR_W.into()), file_group_descriptor(&[png])),
            (ClipFormat::Named("UniformResourceLocatorW".into()), "about:logo\0".encode_utf16().flat_map(u16::to_le_bytes).collect()),
            (ClipFormat::Named("HTML Format".into()), b"Version:0.9".to_vec()),
            (ClipFormat::Standard(clipboard::CF_UNICODETEXT), "about:logo\0".encode_utf16().flat_map(u16::to_le_bytes).collect()),
            (ClipFormat::Named("PNG".into()), b"\x89PNG....".to_vec()),
            (ClipFormat::Standard(clipboard::CF_DIB), vec![0; 48]),
        ];
        if with_file {
            entries.push((ClipFormat::Standard(CF_HDROP), clipboard::dropfiles(&["C:\\Users\\a\\AppData\\Local\\Temp\\logo.png"], (0, 0), true)));
            entries.push((ClipFormat::Named("Preferred DropEffect".into()), DROPEFFECT_MOVE.to_le_bytes().to_vec()));
        }
        let _ = ctx;
        entries
    }

    #[test]
    fn the_shell_takes_files_then_files_not_on_a_disk_then_a_picture_then_text() {
        let ctx = process(&[]);
        let all = COPY | MOVE | DROPEFFECT_LINK;
        // Firefox's picture: its file first, moved from where Firefox
        // made it (as Explorer takes it).
        let takes = shell_takes(&firefox_picture(&ctx, true));
        assert_eq!(takes, ShellTakes::Files(vec!["C:\\Users\\a\\AppData\\Local\\Temp\\logo.png".into()]));
        assert_eq!(shell_drop_effect(&takes, 0, all), MOVE);
        // Without it: the file that is not on a disk, copied (the source
        // keeps it), whatever the keys.
        let takes = shell_takes(&firefox_picture(&ctx, false));
        assert_eq!(takes, ShellTakes::Virtual(vec![Virtual { name: "logo.png".into(), dir: false, size: Some(9), written: None }]));
        assert_eq!(shell_drop_effect(&takes, 0, all), COPY);
        assert_eq!(shell_drop_effect(&takes, MK_SHIFT, all), COPY);
        assert_eq!(shell_drop_effect(&takes, 0, MOVE), 0, "a source that only lets it be moved");
        // A picture alone.
        let dib = vec![(ClipFormat::Standard(clipboard::CF_DIB), vec![0; 48])];
        assert_eq!(shell_takes(&dib), ShellTakes::Picture);
        // Firefox's selected text: its Unicode text (not the HTML).
        let text: Vec<u8> = "The Beast continued its studies\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let selection = vec![
            (ClipFormat::Named("text/_moz_htmlcontext".into()), b"<html>".to_vec()),
            (ClipFormat::Named("HTML Format".into()), b"Version:0.9".to_vec()),
            (ClipFormat::Standard(clipboard::CF_UNICODETEXT), text),
            (ClipFormat::Standard(clipboard::CF_TEXT), b"The Beast continued its studies\0".to_vec()),
        ];
        let takes = shell_takes(&selection);
        assert_eq!(takes, ShellTakes::Text("The Beast continued its studies".into()));
        assert_eq!(shell_drop_effect(&takes, 0, COPY | MOVE), COPY, "copied: the program keeps its text");
        // ANSI text alone; blank text is nothing.
        assert_eq!(shell_takes(&[(ClipFormat::Standard(clipboard::CF_TEXT), b"caf\xe9\0".to_vec())]), ShellTakes::Text("caf\u{e9}".into()));
        assert_eq!(shell_takes(&[(ClipFormat::Standard(clipboard::CF_TEXT), b"  \r\n\0".to_vec())]), ShellTakes::Nothing);
        assert_eq!(shell_drop_effect(&ShellTakes::Nothing, 0, all), 0);
    }

    #[test]
    fn a_file_group_descriptor_names_files_and_folders_in_either_form() {
        let files = vec![
            Virtual { name: "Album".into(), dir: true, size: None, written: None },
            Virtual { name: "Album\\Zażółć.png".into(), dir: false, size: Some(5_000_000_000), written: Some(0x01DB_0000_1234_5678) },
        ];
        let bytes = file_group_descriptor(&files);
        assert_eq!(bytes.len(), 4 + 2 * 592);
        assert_eq!(virtual_files(&[(ClipFormat::Named(FILE_DESCRIPTOR_W.into()), bytes)]), files);
        // FILEGROUPDESCRIPTORA: FD_FILESIZE alone, the name in the code page.
        let mut ansi = 1u32.to_le_bytes().to_vec();
        let mut d = vec![0u8; 332];
        d[0..4].copy_from_slice(&FD_FILESIZE.to_le_bytes());
        d[68..72].copy_from_slice(&42u32.to_le_bytes());
        d[72..80].copy_from_slice(b"note.txt");
        ansi.extend_from_slice(&d);
        assert_eq!(virtual_files(&[(ClipFormat::Named(FILE_DESCRIPTOR_A.into()), ansi)]), [Virtual { name: "note.txt".into(), dir: false, size: Some(42), written: None }]);
        // Cut short: the files that are whole.
        let short = file_group_descriptor(&files)[..4 + 592 + 10].to_vec();
        assert_eq!(virtual_files(&[(ClipFormat::Named(FILE_DESCRIPTOR_W.into()), short)]).len(), 1);
        assert!(virtual_files(&[]).is_empty());
    }

    #[test]
    fn text_dragged_onto_the_shell_is_copied_there() {
        // Text selected in a program and dragged over the desktop: the
        // copy pointer, and the text handed to the shell.
        let log = Log::default();
        let ctx = process(&moves(1));
        publish_screen(Screen { views: Vec::new(), shell: ShellPlaces { desktop: true, ..Default::default() } });
        let text: Vec<u8> = "hello\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let offered = vec![(clipboard::CF_UNICODETEXT, text)];
        let handles = globals(&ctx, &offered);
        let mut memory = guest_offering(4, &log, vec![S_OK, DRAGDROP_S_DROP], COPY, S_OK, offered, Vec::new(), handles);
        assert_eq!(do_drag_drop(&ctx, &mut memory, DATA, Some(SOURCE), COPY | MOVE, 0x400), DRAGDROP_S_DROP);
        assert_eq!(memory.read_u32(0x400), Some(COPY));
        assert!(calls(&log).contains(&("GiveFeedback", COPY)));
        let drops = take_shell_drops();
        assert_eq!(drops.len(), 1);
        assert_eq!(shell_takes(&drops[0].entries), ShellTakes::Text("hello".into()));
        assert_eq!(drops[0].effect, COPY);
    }

    /// A drag image of 2 x 2 for the drags of DATA (as the source
    /// helper's InitializeFromBitmap gives one).
    fn with_drag_image(ctx: &ApiContext) {
        let image = crate::win32::cursor::PointerImage { width: 2, height: 2, hot: (1, 1), pixels: vec![0xFFFF_0000; 4] };
        ctx.shared.borrow_mut().ext.get_mut::<DragImages>().0.insert(DATA, std::sync::Arc::new(image));
    }

    #[test]
    fn the_drag_image_goes_before_the_shell_asks_about_a_drop() {
        // #722: Firefox's picture dropped on the desktop where the file
        // already is: while the shell asks to replace or skip it (the
        // source waits for it), the pointer is the program's own, with no
        // drag image, and the desktop's mouse is its own again.
        let log = Log::default();
        let ctx = process(&moves(1));
        publish_screen(Screen { views: Vec::new(), shell: ShellPlaces { desktop: true, ..Default::default() } });
        with_drag_image(&ctx);
        ctx.shared.borrow().gui.shown.set_cursor_handle(Shape::Hand.handle());
        let text: Vec<u8> = "hello\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let offered = vec![(clipboard::CF_UNICODETEXT, text)];
        let handles = globals(&ctx, &offered);
        let mut memory = guest_offering(4, &log, vec![S_OK, S_OK, DRAGDROP_S_DROP], COPY, S_OK, offered, Vec::new(), handles);
        memory.host = true;
        let shown = ctx.shared.borrow().gui.shown.share();
        // The desktop meanwhile: what the pointer shows while the drag
        // goes on, and while the shell has the drop.
        let seen: Rc<RefCell<Vec<(bool, bool, Shape)>>> = Rc::default();
        let (watch, record) = (shown.clone(), seen.clone());
        memory.on_pump = Some(Box::new(move || {
            let pointer = watch.pointer();
            let drops = take_shell_drops();
            record.borrow_mut().push((drops.is_empty(), pointer.drag.is_some(), pointer.shape));
            for drop in drops {
                record.borrow_mut().push((false, watch.in_drag(), watch.cursor()));
                shell_drop_done(drop.id);
            }
        }));
        assert_eq!(do_drag_drop(&ctx, &mut memory, DATA, Some(SOURCE), COPY | MOVE, 0x400), DRAGDROP_S_DROP);
        let seen = seen.borrow();
        let asked = seen.iter().position(|s| !s.0).expect("the shell had the drop while the source waited");
        assert!(seen[..asked].iter().any(|s| s.1), "the image went along before the drop: {seen:?}");
        assert_eq!(seen[asked], (false, false, Shape::Hand), "while the shell asks: no drag image, the program's pointer");
        assert_eq!(seen[asked + 1], (false, false, Shape::Hand), "and the mouse is not the drag's");
        assert!(shown.pointer().drag.is_none());
        assert_eq!(shown.cursor(), Shape::Hand);
    }

    #[test]
    fn a_target_in_the_program_drops_with_the_drag_image_gone() {
        // As ole32 releases the mouse before IDropTarget::Drop (and the
        // target helper's Drop hides the image): a Drop that asks the user
        // something does it with no drag image under the pointer (#722).
        let log = Log::default();
        let ctx = process(&moves(1));
        with_drag_image(&ctx);
        let mut memory = guest(4, &log, vec![S_OK, DRAGDROP_S_DROP], COPY, S_OK, None, 0);
        let shown = ctx.shared.borrow().gui.shown.share();
        let seen: Rc<RefCell<Vec<(&'static str, bool, bool)>>> = Rc::default();
        let (watch, record) = (shown.clone(), seen.clone());
        let mut code = std::mem::replace(&mut memory.code, Box::new(|_, _, _| 0));
        memory.code = Box::new(move |bytes, func, args| {
            match func {
                0x9104 => record.borrow_mut().push(("DragOver", watch.in_drag(), watch.pointer().drag.is_some())),
                0x9106 => record.borrow_mut().push(("Drop", watch.in_drag(), watch.pointer().drag.is_some())),
                _ => {}
            }
            code(bytes, func, args)
        });
        assert_eq!(drag(&ctx, &mut memory, COPY), (DRAGDROP_S_DROP, COPY));
        assert_eq!(*seen.borrow(), [("DragOver", true, true), ("Drop", false, false)]);
    }

    #[test]
    fn no_drag_image_is_left_however_the_drag_ends() {
        // #722: Esc, a target that refuses, a source that cancels, and
        // a program whose input ends (it is exiting): the drag image and
        // the drag's pointer go, and the program's own pointer is back.
        let ends: [(&str, Vec<RawInput>, Vec<u32>, u32); 4] = [
            ("Esc", vec![RawInput::Key { vk: 0x1B, down: true, ch: None, origin: None, given: None }], vec![S_OK, DRAGDROP_S_CANCEL], COPY),
            ("a target that refuses", moves(1), vec![S_OK, DRAGDROP_S_DROP], DROPEFFECT_NONE),
            ("the source cancels", moves(1), vec![S_OK, DRAGDROP_S_CANCEL], COPY),
            ("no more input", Vec::new(), Vec::new(), COPY),
        ];
        for (why, input, answers, sets) in ends {
            let ctx = process(&input);
            with_drag_image(&ctx);
            ctx.shared.borrow().gui.shown.set_cursor_handle(Shape::IBeam.handle());
            let mut memory = guest(4, &Log::default(), answers, sets, S_OK, None, 0);
            let _ = drag(&ctx, &mut memory, COPY);
            let shown = ctx.shared.borrow().gui.shown.share();
            assert!(!shown.in_drag(), "{why}");
            assert!(shown.pointer().drag.is_none(), "{why}");
            assert_eq!(shown.cursor(), Shape::IBeam, "{why}");
        }
    }

    #[test]
    fn files_not_on_a_disk_are_read_from_the_sources_streams_when_dropped() {
        // FileGroupDescriptorW and FileContents (a stream for each file, as
        // Firefox gives a picture): at the drop each file's bytes are read
        // (a folder has none), in the descriptor's order.
        let log = Log::default();
        let ctx = process(&moves(1));
        publish_screen(Screen { views: Vec::new(), shell: ShellPlaces { desktop: true, ..Default::default() } });
        let files = vec![
            Virtual { name: "a.png".into(), dir: false, size: Some(12), written: None },
            Virtual { name: "Album".into(), dir: true, size: None, written: None },
            Virtual { name: "Album\\b.txt".into(), dir: false, size: None, written: None },
        ];
        let descriptor = clipboard::id_of(&ctx, &ClipFormat::Named(FILE_DESCRIPTOR_W.into()));
        let contents = clipboard::id_of(&ctx, &ClipFormat::Named(FILE_CONTENTS.into()));
        let offered = vec![(descriptor, file_group_descriptor(&files)), (contents, b"nothing".to_vec())];
        let streams = vec![b"PNG bytes and more past its size".to_vec(), Vec::new(), b"text in b".to_vec()];
        let handles = globals(&ctx, &offered);
        let mut memory = guest_offering(4, &log, vec![S_OK, DRAGDROP_S_DROP], COPY, S_OK, offered, streams, handles);
        assert_eq!(do_drag_drop(&ctx, &mut memory, DATA, Some(SOURCE), COPY | MOVE, 0x400), DRAGDROP_S_DROP);
        assert_eq!(memory.read_u32(0x400), Some(COPY));
        let drops = take_shell_drops();
        assert_eq!(drops.len(), 1);
        assert_eq!(contents_of(&drops[0].entries), [&b"PNG bytes an"[..], b"", b"text in b"], "as long as the descriptor says");
        let asked: Vec<u32> = calls(&log).iter().filter(|c| c.0 == "FileContents").map(|c| c.1).collect();
        assert_eq!(asked, [0, 2], "not asked for the folder");
        // A target in another program gets each file by its index.
        let object = snapshot_object(&ctx, &mut memory, drops[0].entries.clone());
        let layout = OleLayout { x64: false };
        let mut format = layout.formatetc(contents, TYMED_HGLOBAL);
        format[12..16].copy_from_slice(&2u32.to_le_bytes());
        memory.write_bytes(0x3800, &format).unwrap();
        assert_eq!(data_method(&ctx, &mut memory, "GetData", &[object, 0x3800, 0x3900]), S_OK);
        let handle = memory.read_u32(0x3904).unwrap();
        assert_eq!(memory.read_bytes(handle, 9).unwrap(), b"text in b");
        format[12..16].copy_from_slice(&7u32.to_le_bytes());
        memory.write_bytes(0x3800, &format).unwrap();
        assert_eq!(data_method(&ctx, &mut memory, "GetData", &[object, 0x3800, 0x3900]), DV_E_FORMATETC);
    }

    #[test]
    fn the_shell_says_when_it_is_done_with_a_drop() {
        assert!(!take_shell_done(41));
        shell_drop_done(41);
        assert!(take_shell_done(41));
        assert!(!take_shell_done(41), "taken once");
        // Without a desktop the source does not wait for it.
        let ctx = process(&[]);
        let mut memory = guest(4, &Log::default(), vec![], COPY, S_OK, None, 0);
        let since = crate::win32::clock::uptime_us();
        wait_for_shell(&ctx, &mut memory, 42);
        assert!(crate::win32::clock::uptime_us() - since < 1_000_000);
    }

    #[test]
    fn while_the_pointer_rests_the_drag_goes_on_every_50_ms() {
        // With a desktop and no input, ole32's timer: each tick asks the
        // source and tells the target DragOver again.
        let log = Log::default();
        let ctx = process(&[]);
        let mut memory = guest(4, &log, vec![S_OK, S_OK, S_OK, DRAGDROP_S_DROP], COPY, S_OK, None, 0);
        memory.host = true;
        let since = crate::win32::clock::uptime_us();
        assert_eq!(drag(&ctx, &mut memory, COPY), (DRAGDROP_S_DROP, COPY));
        let took = crate::win32::clock::uptime_us() - since;
        let names: Vec<&str> = calls(&log).iter().map(|c| c.0).collect();
        assert_eq!(names.iter().filter(|n| **n == "QueryContinueDrag").count(), 4);
        assert_eq!(names.iter().filter(|n| **n == "DragOver").count(), 3);
        assert_eq!(names.last(), Some(&"Drop"));
        assert!(took >= 3 * DRAG_TICK_US - 5_000, "three ticks: {took} us");
    }

    /// The wire as a test sees it: what was sent, the answers to give.
    #[derive(Default)]
    struct FakeWire {
        sent: Vec<(u32, u32, u32, Payload, bool)>,
        answers: std::collections::HashMap<u64, u32>,
        abandoned: Vec<u64>,
        dead: Vec<u32>,
    }

    impl Wire for FakeWire {
        fn send(&mut self, pid: u32, hwnd: u32, message: u32, payload: &Payload, answered: bool) -> u64 {
            self.sent.push((pid, hwnd, message, payload.clone(), answered));
            self.sent.len() as u64
        }
        fn answer(&mut self, id: u64) -> Option<u32> {
            self.answers.remove(&id)
        }
        fn alive(&mut self, pid: u32) -> bool {
            !self.dead.contains(&pid)
        }
        fn abandon(&mut self, _pid: u32, id: u64) {
            self.abandoned.push(id);
        }
    }

    impl FakeWire {
        fn messages(&self) -> Vec<(u32, u32)> {
            self.sent.iter().map(|s| (s.1, s.2)).collect()
        }
        /// The last message sent is answered `effect`.
        fn answer_last(&mut self, effect: u32) {
            self.answers.insert(self.sent.len() as u64, effect);
        }
    }

    #[test]
    fn the_shells_drag_tells_the_program_under_the_pointer_and_shows_its_answer() {
        let mut wire = FakeWire::default();
        let entries = file_entries(&["C:\\a.txt"]);
        let mut out = Outgoing::new(entries.clone(), COPY | MOVE | DROPEFFECT_LINK);
        let program = Some((7, 0x40));
        // Over the program: DragEnter with the files; not known yet.
        assert!(!out.step(&mut wire, (10, 10), MK_LBUTTON, program, 0));
        assert_eq!(wire.messages(), [(0x40, DRAG_ENTER)]);
        assert_eq!(wire.sent[0].3.entries, entries);
        assert!(wire.sent[0].4, "answered");
        assert_eq!(out.effect(), None);
        // Moves while it has not answered: nothing more sent.
        out.step(&mut wire, (12, 10), MK_LBUTTON, program, 1_000);
        assert_eq!(wire.sent.len(), 1);
        // It answers copy: the effect, and the move told with DragOver.
        wire.answer_last(COPY);
        assert!(out.step(&mut wire, (14, 10), MK_LBUTTON, program, 2_000));
        assert_eq!(out.effect(), Some(COPY));
        assert_eq!(wire.messages()[1], (0x40, DRAG_OVER));
        assert_eq!((wire.sent[1].3.at, wire.sent[1].3.entries.len()), ((14, 10), 0));
        // It answers that it takes nothing there now (NO_TARGET): none.
        wire.answer_last(NO_TARGET);
        assert!(out.step(&mut wire, (14, 10), MK_LBUTTON, program, 3_000));
        assert_eq!(out.effect(), Some(DROPEFFECT_NONE));
        assert_eq!(wire.sent.len(), 2, "the pointer rests: nothing until the timer");
        // The pointer rests: DragOver again after 50 ms; Ctrl pressed: at once.
        out.step(&mut wire, (14, 10), MK_LBUTTON, program, 2_000 + DRAG_TICK_US);
        assert_eq!(wire.messages()[2], (0x40, DRAG_OVER));
        wire.answer_last(MOVE);
        out.step(&mut wire, (14, 10), MK_LBUTTON | MK_CONTROL, program, 2_000 + DRAG_TICK_US + 10);
        assert_eq!(out.effect(), Some(MOVE));
        assert_eq!((wire.messages()[3], wire.sent[3].3.keys), ((0x40, DRAG_OVER), MK_LBUTTON | MK_CONTROL));
        // Off to another program's window: DragLeave (not waited for), the
        // DragOver awaited given up, DragEnter there.
        assert!(out.step(&mut wire, (300, 10), MK_LBUTTON, Some((8, 0x80)), 200_000));
        assert_eq!(wire.messages()[4..], [(0x40, DRAG_LEAVE), (0x80, DRAG_ENTER)]);
        assert!(!wire.sent[4].4);
        assert_eq!(wire.abandoned, [4]);
        assert_eq!(out.target(), Some((8, 0x80)));
        // Dropped there once it said copy: Drop.
        wire.answer_last(COPY);
        out.step(&mut wire, (300, 10), MK_LBUTTON, Some((8, 0x80)), 201_000);
        assert!(out.drop(&mut wire, (300, 10), 0));
        assert_eq!(wire.messages().last(), Some(&(0x80, DRAG_DROP)));
    }

    #[test]
    fn a_program_that_refuses_or_does_not_answer_takes_nothing() {
        let entries = file_entries(&["C:\\a.txt"]);
        // It refused: let go of with DragLeave, no Drop.
        let mut wire = FakeWire::default();
        let mut out = Outgoing::new(entries.clone(), COPY);
        out.step(&mut wire, (10, 10), MK_LBUTTON, Some((7, 0x40)), 0);
        wire.answer_last(NO_TARGET);
        out.step(&mut wire, (10, 10), MK_LBUTTON, Some((7, 0x40)), 1_000);
        assert_eq!(out.effect(), Some(DROPEFFECT_NONE));
        assert!(!out.drop(&mut wire, (10, 10), 0));
        assert_eq!(wire.messages(), [(0x40, DRAG_ENTER), (0x40, DRAG_LEAVE)]);
        // Dropped before it answered DragEnter: that is taken back and the
        // files arrive all at once.
        let mut wire = FakeWire::default();
        let mut out = Outgoing::new(entries.clone(), COPY);
        out.step(&mut wire, (10, 10), MK_LBUTTON, Some((7, 0x40)), 0);
        assert!(out.drop(&mut wire, (10, 10), 0));
        assert_eq!(wire.messages(), [(0x40, DRAG_ENTER), (0x40, DROP_FILES)]);
        assert_eq!((wire.abandoned.clone(), wire.sent[1].3.entries.clone()), (vec![1], entries.clone()));
        // A program that ended, or did not answer in time: nothing.
        let mut wire = FakeWire::default();
        let mut out = Outgoing::new(entries.clone(), COPY);
        out.step(&mut wire, (10, 10), MK_LBUTTON, Some((7, 0x40)), 0);
        wire.dead.push(7);
        assert!(out.step(&mut wire, (10, 10), MK_LBUTTON, Some((7, 0x40)), 1_000));
        assert_eq!((out.effect(), wire.abandoned.clone()), (Some(DROPEFFECT_NONE), vec![1]));
        let mut wire = FakeWire::default();
        let mut out = Outgoing::new(entries, COPY);
        out.step(&mut wire, (10, 10), MK_LBUTTON, Some((7, 0x40)), 0);
        out.step(&mut wire, (10, 10), MK_LBUTTON, Some((7, 0x40)), REMOTE_WAIT_MS * 1000 - 1);
        assert_eq!(out.effect(), None, "still waiting");
        out.step(&mut wire, (10, 10), MK_LBUTTON, Some((7, 0x40)), REMOTE_WAIT_MS * 1000);
        assert_eq!(out.effect(), Some(DROPEFFECT_NONE));
        // Off every program: it left, and no effect to show.
        out.step(&mut wire, (10, 10), MK_LBUTTON, None, REMOTE_WAIT_MS * 1000 + 1);
        assert_eq!((out.effect(), out.target()), (None, None));
        assert_eq!(wire.messages().last(), Some(&(0x40, DRAG_LEAVE)));
    }

    #[test]
    fn the_shells_drag_as_the_program_hears_it_runs_its_target() {
        // The target's side of an Outgoing drag: DragEnter, DragOver,
        // Drop of the shell's files on a registered target.
        let log = Log::default();
        let ctx = process(&[]);
        let mut memory = guest(4, &log, vec![], COPY, S_OK, None, 0);
        assert_eq!(register(&ctx, &mut memory, 0x40, TARGET), S_OK);
        let mut wire = FakeWire::default();
        let mut out = Outgoing::new(file_entries(&["C:\\a.txt"]), COPY | MOVE);
        let serve_last = |wire: &mut FakeWire, memory: &mut Guest| {
            let (_, hwnd, message, payload, _) = wire.sent.last().unwrap().clone();
            let bytes = payload.encode();
            memory.write_bytes(0x3000, &bytes).unwrap();
            serve(&ctx, memory, hwnd, message, bytes.len() as u32, 0x3000)
        };
        out.step(&mut wire, (40, 40), MK_LBUTTON, Some((7, 0x40)), 0);
        let answer = serve_last(&mut wire, &mut memory);
        wire.answer_last(answer);
        out.step(&mut wire, (45, 45), MK_LBUTTON, Some((7, 0x40)), 1_000);
        assert_eq!(out.effect(), Some(COPY));
        let answer = serve_last(&mut wire, &mut memory);
        wire.answer_last(answer);
        out.step(&mut wire, (45, 45), MK_LBUTTON, Some((7, 0x40)), 2_000);
        assert!(out.drop(&mut wire, (45, 45), 0));
        serve_last(&mut wire, &mut memory);
        assert_eq!(calls(&log).iter().map(|c| c.0).collect::<Vec<_>>(), ["DragEnter", "DragOver", "Drop"]);
    }

    #[test]
    fn a_picture_offered_as_a_file_too_is_not_read_from_its_stream() {
        // Firefox gives its picture both as a file it made (CF_HDROP) and
        // as one not on a disk: the shell takes the file, so its stream is
        // not read.
        let log = Log::default();
        let ctx = process(&moves(1));
        publish_screen(Screen { views: Vec::new(), shell: ShellPlaces { desktop: true, ..Default::default() } });
        let files = vec![Virtual { name: "Untitled.png".into(), dir: false, size: Some(4), written: None }];
        let descriptor = clipboard::id_of(&ctx, &ClipFormat::Named(FILE_DESCRIPTOR_W.into()));
        let contents = clipboard::id_of(&ctx, &ClipFormat::Named(FILE_CONTENTS.into()));
        let temp = "C:\\Users\\a\\AppData\\Local\\Temp\\Untitled.png";
        let offered = vec![(descriptor, file_group_descriptor(&files)), (contents, Vec::new()), (CF_HDROP, clipboard::dropfiles(&[temp], (0, 0), true))];
        let handles = globals(&ctx, &offered);
        let mut memory = guest_offering(4, &log, vec![S_OK, DRAGDROP_S_DROP], COPY, S_OK, offered, vec![b"\x89PNG".to_vec()], handles);
        assert_eq!(do_drag_drop(&ctx, &mut memory, DATA, Some(SOURCE), COPY | MOVE, 0x400), DRAGDROP_S_DROP);
        let drops = take_shell_drops();
        assert_eq!(shell_takes(&drops[0].entries), ShellTakes::Files(vec![temp.into()]));
        assert!(!calls(&log).iter().any(|c| c.0 == "FileContents"));
    }

    /// A source offering three files not on a disk (a picture of 12
    /// bytes, a folder, a text file), each one's FileContents a stream.
    fn virtual_source(log: &Log, answers: Vec<u32>) -> (ApiContext, Guest, Vec<Virtual>, Vec<(ClipFormat, Vec<u8>)>) {
        let ctx = process(&moves(1));
        let files = vec![
            Virtual { name: "a.png".into(), dir: false, size: Some(12), written: None },
            Virtual { name: "Album".into(), dir: true, size: None, written: None },
            Virtual { name: "Album\\b.txt".into(), dir: false, size: None, written: None },
        ];
        let descriptor = clipboard::id_of(&ctx, &ClipFormat::Named(FILE_DESCRIPTOR_W.into()));
        let contents = clipboard::id_of(&ctx, &ClipFormat::Named(FILE_CONTENTS.into()));
        let offered = vec![(descriptor, file_group_descriptor(&files)), (contents, b"nothing".to_vec())];
        let streams = vec![b"PNG bytes and more past its size".to_vec(), Vec::new(), b"text in b".to_vec()];
        let handles = globals(&ctx, &offered);
        let memory = guest_offering(4, log, answers, COPY, S_OK, offered, streams, handles);
        // What a copy of it holds: the descriptor, and FileContents read
        // without an index (no file's).
        let copy = vec![(ClipFormat::Named(FILE_DESCRIPTOR_W.into()), file_group_descriptor(&files)), (ClipFormat::Named(FILE_CONTENTS.into()), b"nothing".to_vec())];
        (ctx, memory, files, copy)
    }

    /// GetData of FileContents file `index` from data object `object`:
    /// its HRESULT and bytes.
    fn file_contents(ctx: &ApiContext, memory: &mut Guest, object: u32, index: u32, method: &str) -> (u32, Vec<u8>) {
        let contents = clipboard::id_of(ctx, &ClipFormat::Named(FILE_CONTENTS.into()));
        let mut format = OleLayout { x64: false }.formatetc(contents, TYMED_HGLOBAL);
        format[12..16].copy_from_slice(&index.to_le_bytes());
        memory.write_bytes(0x3800, &format).unwrap();
        let hr = data_method(ctx, memory, method, &[object, 0x3800, 0x3900]);
        if hr != S_OK || method != "GetData" {
            return (hr, Vec::new());
        }
        let handle = memory.read_u32(0x3904).unwrap();
        let size = ctx.shared.borrow().heap.size_of(handle).unwrap_or(0) as usize;
        (hr, memory.read_bytes(handle, size).unwrap())
    }

    #[test]
    fn a_target_in_another_program_gets_each_file_from_the_source_while_the_drag_goes_on() {
        // #680: Firefox's picture (FileGroupDescriptorW + FileContents)
        // dragged over another program: its target's GetData(FileContents,
        // lindex) is read from the source's own data object, then and
        // there, as cross-process COM gives it on Windows.
        let source_log = Log::default();
        let (source_ctx, mut source_memory, files, copy) = virtual_source(&source_log, vec![]);
        with_asks(|asks| asks.live.push((77, 5)));
        TEST_SOURCE.with(|s| {
            *s.borrow_mut() = Some(Box::new(move || {
                answer_asks(&source_ctx, &mut source_memory, 77, DATA, &files);
            }))
        });
        // The target's program: a copy of what the source offers, of drag 77.
        let ctx = process(&[]);
        let mut memory = guest(4, &Log::default(), vec![], COPY, S_OK, None, 0);
        let object = snapshot_object(&ctx, &mut memory, copy);
        snapshot_live(&ctx, object, 77);
        assert_eq!(file_contents(&ctx, &mut memory, object, 2, "GetData"), (S_OK, b"text in b".to_vec()));
        assert_eq!(file_contents(&ctx, &mut memory, object, 0, "GetData"), (S_OK, b"PNG bytes and more past its size".to_vec()), "all the source gives, whatever size the descriptor names");
        assert_eq!(file_contents(&ctx, &mut memory, object, 1, "GetData").0, DV_E_FORMATETC, "a folder has no bytes");
        assert_eq!(file_contents(&ctx, &mut memory, object, 9, "GetData").0, DV_E_FORMATETC, "no such file");
        let asked: Vec<u32> = calls(&source_log).iter().filter(|c| c.0 == "FileContents").map(|c| c.1).collect();
        assert_eq!(asked, [2, 0], "read from the source when asked (not the folder, not a file it lacks)");
        // QueryGetData says it is offered without reading a file.
        assert_eq!(file_contents(&ctx, &mut memory, object, 0, "QueryGetData").0, S_OK);
        assert_eq!(calls(&source_log).iter().filter(|c| c.0 == "FileContents").count(), 2);
        // Once the drag is over the source is not asked, and what the copy
        // took without an index is no file's.
        drag_over(77);
        assert_eq!(file_contents(&ctx, &mut memory, object, 2, "GetData").0, DV_E_FORMATETC);
        assert_eq!(file_contents(&ctx, &mut memory, object, 0, "GetData").0, DV_E_FORMATETC);
        assert_eq!(calls(&source_log).iter().filter(|c| c.0 == "FileContents").count(), 2);
        TEST_SOURCE.with(|s| s.borrow_mut().take());
    }

    #[test]
    fn the_drag_loop_answers_what_targets_ask_until_it_ends() {
        // The source's side: while DoDragDrop goes on its loop reads the
        // files targets in other programs ask for; when it ends, what is
        // still asked is answered with nothing and the drag is asked no more.
        let log = Log::default();
        let (ctx, mut memory, _, _) = virtual_source(&log, vec![S_OK, S_OK, DRAGDROP_S_DROP]);
        let mut inner = std::mem::replace(&mut memory.code, Box::new(|_, _, _| 0));
        let asked = Rc::new(RefCell::new(Vec::new()));
        let seen = asked.clone();
        let mut queries = 0;
        memory.code = Box::new(move |bytes, func, args| {
            if func == 0x9003 {
                queries += 1;
                // (Each QueryContinueDrag: what a target asks meanwhile.)
                let session = with_asks(|asks| asks.live.last().map(|l| l.0)).expect("the drag is going on");
                // (No copy was taken, nor sizes read, for a target of
                // this program: each file whole.)
                let index = match queries {
                    1 => 2,
                    _ => 0,
                };
                with_asks(|asks| {
                    asks.next += 1;
                    asks.asked.push((asks.next, session, index));
                    seen.borrow_mut().push((asks.next, session));
                });
            }
            inner(bytes, func, args)
        });
        assert_eq!(register(&ctx, &mut memory, 0x40, TARGET), S_OK);
        assert_eq!(do_drag_drop(&ctx, &mut memory, DATA, Some(SOURCE), COPY, 0x400), DRAGDROP_S_DROP);
        let asked = asked.borrow().clone();
        assert_eq!(asked.len(), 3);
        let session = asked[0].1;
        let answer = |id: u64| with_asks(|asks| asks.answered.iter().find(|a| a.0 == id).map(|a| a.1.clone()));
        assert_eq!(answer(asked[0].0), Some(Some(b"text in b".to_vec())));
        assert_eq!(answer(asked[1].0), Some(Some(b"PNG bytes and more past its size".to_vec())));
        // Asked as the source dropped: answered with nothing.
        assert_eq!(answer(asked[2].0), Some(None));
        assert!(!drag_going_on(session));
        with_asks(|asks| asks.answered.clear());
    }

    #[test]
    fn the_drag_image_the_source_helper_is_given_goes_along_under_the_pointer() {
        // #666: Firefox makes CLSID_DragDropHelper, gives its
        // IDragSourceHelper the picture of what it drags
        // (InitializeFromBitmap) and calls DoDragDrop: the image is shown
        // under the pointer while the drag goes on. Qt asks the same object
        // for IDropTargetHelper in its drop target.
        let log = Log::default();
        let ctx = process(&moves(2));
        let shown = ctx.shared.borrow().gui.shown.share();
        let mut memory = guest(4, &log, vec![S_OK, S_OK, DRAGDROP_S_DROP], COPY, S_OK, None, 0);
        memory.write_bytes(0x3000, &IID_IDRAGSOURCEHELPER).unwrap();
        assert_eq!(create_helper(&ctx, &mut memory, 0x99, 0x3000, 0x3100), CLASS_E_NOAGGREGATION);
        assert_eq!(create_helper(&ctx, &mut memory, 0, 0x3000, 0x3100), S_OK);
        let source = memory.read_u32(0x3100).unwrap();
        assert_ne!(source, 0);
        memory.write_bytes(0x3000, &IID_IDROPTARGETHELPER).unwrap();
        assert_eq!(helper_method(&ctx, &mut memory, "DragSrcHelper_QueryInterface", &[source, 0x3000, 0x3104]), S_OK);
        let target = memory.read_u32(0x3104).unwrap();
        assert_eq!(target, source + 4, "its second interface");
        assert_ne!(memory.read_u32(target).unwrap(), memory.read_u32(source).unwrap(), "with its own vtable");
        memory.write_bytes(0x3000, &IID_IDRAGSOURCEHELPER2).unwrap();
        assert_eq!(helper_method(&ctx, &mut memory, "DropTgtHelper_QueryInterface", &[target, 0x3000, 0x3108]), S_OK);
        assert_eq!(memory.read_u32(0x3108), Some(source));
        memory.write_bytes(0x3000, &IID_IDATAOBJECT).unwrap();
        assert_eq!(helper_method(&ctx, &mut memory, "DropTgtHelper_QueryInterface", &[target, 0x3000, 0x310C]), E_NOINTERFACE);
        assert_eq!(memory.read_u32(0x310C), Some(0));
        // The target's calls are taken.
        assert_eq!(helper_method(&ctx, &mut memory, "DropTgtHelper_DragEnter", &[target, 0x40, DATA, 0x3000, COPY]), S_OK);
        assert_eq!(helper_method(&ctx, &mut memory, "DropTgtHelper_DragLeave", &[target]), S_OK);
        // SHDRAGIMAGE { 2 x 2, picked up at (1, 1), a 32-bit bitmap with
        // alpha, no colour key }.
        let mut surface = crate::win32::gfx::Surface::new(2, 2, 32);
        surface.alpha = true;
        surface.pixels.copy_from_slice(&[0xFFFF_0000, 0x8040_0000, 0, 0xFF00_00FF]);
        let bitmap = crate::win32::gdi::insert_bitmap(&ctx, surface);
        for (at, value) in [(0, 2), (4, 2), (8, 1), (12, 1), (16, bitmap), (20, 0)] {
            memory.write_u32(0x3200 + at, value).unwrap();
        }
        assert_eq!(helper_method(&ctx, &mut memory, "DragSrcHelper_InitializeFromBitmap", &[source, 0x3200, 0]), E_INVALIDARG);
        assert_eq!(helper_method(&ctx, &mut memory, "DragSrcHelper_InitializeFromBitmap", &[source, 0x3200, DATA]), S_OK);
        assert!(crate::win32::gdi::bitmap_argb(&ctx, &mut memory, bitmap).is_none(), "the helper owns the bitmap and let it go");
        let image = drag_image_of(&ctx, DATA).unwrap();
        assert_eq!((image.width, image.height, image.hot), (2, 2, (1, 1)));
        assert_eq!(image.pixels, [0xFFFF_0000, 0x807F_0000, 0, 0xFF00_00FF]);
        assert_eq!(helper_method(&ctx, &mut memory, "DragSrcHelper_SetFlags", &[source, 1]), S_OK);
        // While the drag goes on the desktop draws it under the pointer.
        let mut inner = std::mem::replace(&mut memory.code, Box::new(|_, _, _| 0));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let during = seen.clone();
        let watching = shown.clone();
        memory.code = Box::new(move |bytes, func, args| {
            if func == 0x9003 {
                during.borrow_mut().push(watching.pointer().drag.map(|d| (d.width, d.hot)));
            }
            inner(bytes, func, args)
        });
        assert_eq!(drag(&ctx, &mut memory, COPY), (DRAGDROP_S_DROP, COPY));
        assert_eq!(seen.borrow().as_slice(), [Some((2, (1, 1))); 3]);
        assert!(shown.pointer().drag.is_none(), "gone with the drag");
        assert!(drag_image_of(&ctx, DATA).is_none());
        // Its references: two more were taken (the second interface, the
        // first again); the last Release frees it.
        assert_eq!(helper_method(&ctx, &mut memory, "DropTgtHelper_Release", &[target]), 2);
        assert_eq!(helper_method(&ctx, &mut memory, "DragSrcHelper_Release", &[source]), 1);
        assert_eq!(helper_method(&ctx, &mut memory, "DragSrcHelper_Release", &[source]), 0);
        assert_eq!(helper_arg_count("DropTgtHelper_DragEnter"), Some(5));
        assert_eq!(helper_arg_count("DragSrcHelper_InitializeFromWindow"), Some(4));
        assert!(HELPER_METHODS.iter().all(|m| helper_arg_count(m).is_some()));
    }

    /// A DROPDESCRIPTION's bytes.
    fn description_bytes(kind: i32, message: &str, insert: &str) -> Vec<u8> {
        let mut bytes = kind.to_le_bytes().to_vec();
        for text in [message, insert] {
            let mut units: Vec<u16> = text.encode_utf16().collect();
            units.resize(260, 0);
            bytes.extend(units.iter().flat_map(|u| u.to_le_bytes()));
        }
        bytes
    }

    #[test]
    fn a_drop_description_reads_as_windows_keeps_it() {
        // #710: DROPDESCRIPTION { type, szMessage[260], szInsert[260] }; %1
        // is where the insert goes; DROPIMAGE_INVALID or no text shows none.
        let copy = DropDescription::parse(&description_bytes(1, "Copy to %1", "DROPTGT")).unwrap();
        assert_eq!(copy, DropDescription { kind: 1, message: "Copy to %1".into(), insert: "DROPTGT".into() });
        assert!(copy.shows());
        assert_eq!(copy.parts(), [("Copy to ".to_string(), false), ("DROPTGT".to_string(), true)]);
        let both = DropDescription { kind: 6, message: "%1 and %1!".into(), insert: "x".into() };
        assert_eq!(both.parts(), [("x".to_string(), true), (" and ".to_string(), false), ("x".to_string(), true), ("!".to_string(), false)]);
        assert!(!DropDescription::parse(&description_bytes(-1, "Copy to %1", "x")).unwrap().shows());
        assert!(!DropDescription::parse(&description_bytes(1, "", "")).unwrap().shows());
        assert_eq!(DropDescription::parse(&[1, 0]), None);
        // The desktop's own, as Explorer's.
        assert_eq!(shell_description(COPY).map(|d| d.parts()), Some(vec![("Copy to ".to_string(), false), ("Desktop".to_string(), true)]));
        assert_eq!(shell_description(MOVE).map(|d| d.kind), Some(crate::win32::cursor::DROPIMAGE_MOVE));
        assert_eq!(shell_description(DROPEFFECT_LINK).map(|d| d.message), Some("Create link in %1".to_string()));
        assert_eq!(shell_description(DROPEFFECT_NONE), None);
    }

    #[test]
    fn a_target_in_another_program_describes_the_drop_to_its_source() {
        // #710: the target's SetData(DropDescription) on its copy of the
        // data object reaches the source's drag; set again it replaces it.
        let ctx = process(&[]);
        let mut memory = guest(4, &Log::default(), vec![], COPY, S_OK, None, 0);
        let object = snapshot_object(&ctx, &mut memory, vec![(ClipFormat::Standard(13), b"h\0i\0\0\0".to_vec())]);
        snapshot_live(&ctx, object, 31);
        let cf = clipboard::id_of(&ctx, &ClipFormat::Named(DROP_DESCRIPTION.into()));
        let set = |memory: &mut Guest, kind: i32| {
            let bytes = description_bytes(kind, "Copy to %1", "DROPTGT");
            let handle = crate::win32::kernel32::global_alloc(&ctx, memory, true, 0x42, bytes.len() as u32);
            let (data, _) = ctx.shared.borrow().heap.global_data(handle).unwrap();
            memory.write_bytes(data, &bytes).unwrap();
            memory.write_bytes(0x3800, &OleLayout { x64: false }.formatetc(cf, TYMED_HGLOBAL)).unwrap();
            OleLayout { x64: false }.write_medium(memory, 0x3900, TYMED_HGLOBAL, handle);
            data_method(&ctx, memory, "SetData", &[object, 0x3800, 0x3900, 1])
        };
        assert_eq!(set(&mut memory, 1), S_OK);
        assert_eq!(description_of(31).map(|d| (d.kind, d.insert)), Some((1, "DROPTGT".to_string())));
        assert_eq!(set(&mut memory, -1), S_OK);
        assert_eq!(description_of(31).map(|d| d.kind), Some(-1));
        // Its drag over: forgotten.
        drag_over(31);
        assert_eq!(description_of(31), None);
        // A copy of no program's drag (the shell's files) tells nobody.
        let other = snapshot_object(&ctx, &mut memory, Vec::new());
        assert_eq!(data_method(&ctx, &mut memory, "Release", &[object]), 0);
        let _ = other;
    }

    /// A drag of this program's, as DoDragDrop's loop has it, over
    /// `current`.
    fn drag_state(ctx: &ApiContext, current: Current, image: Option<crate::win32::cursor::PointerImage>, describes: bool) -> Drag {
        let cell = ctx.shared.borrow_mut().heap.alloc(4).unwrap();
        Drag {
            data: DATA,
            source: Some(SOURCE),
            allowed: COPY,
            effect: COPY,
            calls: Calls { cell },
            escape: false,
            keys: MK_LBUTTON,
            at: (50, 50),
            under: Under::None,
            current,
            copy: Some(file_entries(&["C:\\a.txt", "C:\\b.txt"])),
            session: 41,
            result: DRAGDROP_S_CANCEL,
            done: false,
            image: image.map(std::sync::Arc::new),
            describes,
            described: None,
            cursor: Shape::Arrow.handle(),
        }
    }

    #[test]
    fn the_source_shows_the_drop_description_its_target_gives_if_it_lets_it() {
        // #710: a source whose helper was told DSH_ALLOWDROPDESCRIPTIONTEXT
        // shows the description under the pointer, beside its image; over
        // the desktop, the shell's "Copy to Desktop"; without the flag,
        // the image alone.
        let ctx = process(&[]);
        let mut memory = guest(4, &Log::default(), vec![], COPY, S_OK, None, 0);
        let shown = ctx.shared.borrow().gui.shown.share();
        ctx.shared.borrow().gui.shown.set_in_drag(true);
        let base = crate::win32::cursor::PointerImage { width: 2, height: 2, hot: (1, 1), pixels: vec![0xFFFF_0000; 4] };
        let mut drag = drag_state(&ctx, Current::Remote { pid: 9, hwnd: 0x99 }, Some(base.clone()), true);
        ctx.shared.borrow().gui.shown.set_drag_image(drag.image.clone());
        set_description(41, Some(DropDescription { kind: 1, message: "Copy to %1".into(), insert: "DROPTGT".into() }));
        drag.show_image(&ctx, &mut memory);
        let image = shown.pointer().drag.expect("an image");
        let (lx, ly) = crate::win32::cursor::DESCRIPTION_AT;
        assert_eq!(image.pixel_at((0, 0), lx, ly), Some(0xFF7D_A2CE), "the label's border at its place");
        assert_eq!(image.pixel_at((0, 0), -1, -1), Some(0xFFFF_0000), "the image where it was");
        assert!(image.width > 60, "with its text: {}", image.width);
        // Taken back: the image alone again.
        set_description(41, None);
        drag.show_image(&ctx, &mut memory);
        assert_eq!(shown.pointer().drag.as_deref(), Some(&base));
        // Over the desktop: the shell's description.
        drag.current = Current::Shell;
        drag.show_image(&ctx, &mut memory);
        assert_eq!(drag.described.as_ref().map(|d| d.insert.as_str()), Some("Desktop"));
        // A source that did not allow it: never.
        let mut plain = drag_state(&ctx, Current::Shell, Some(base.clone()), false);
        ctx.shared.borrow().gui.shown.set_drag_image(plain.image.clone());
        plain.show_image(&ctx, &mut memory);
        assert_eq!(plain.described, None);
        assert_eq!(shown.pointer().drag.as_deref(), Some(&base));
        ctx.shared.borrow().gui.shown.set_in_drag(false);
    }

    #[test]
    fn a_drag_without_an_image_shows_the_default_one_a_target_helper_asks_for() {
        // #710: IDropTargetHelper::DragEnter of a drag whose source gave
        // no image: the default one, of what it offers (two files).
        let ctx = process(&[]);
        let mut memory = guest(4, &Log::default(), vec![], COPY, S_OK, None, 0);
        let shown = ctx.shared.borrow().gui.shown.share();
        ctx.shared.borrow().gui.shown.set_in_drag(true);
        let mut drag = drag_state(&ctx, Current::Remote { pid: 9, hwnd: 0x99 }, None, false);
        drag.show_image(&ctx, &mut memory);
        assert!(shown.pointer().drag.is_none(), "not asked for: none");
        // The target's helper, in another program: its copy is of drag 41.
        let object = snapshot_object(&ctx, &mut memory, Vec::new());
        snapshot_live(&ctx, object, 41);
        assert_eq!(drag_session_of(&ctx, object), Some(41));
        assert_eq!(helper_method(&ctx, &mut memory, "DropTgtHelper_DragEnter", &[0x3104, 0x40, object, 0x3000, COPY]), S_OK);
        drag.show_image(&ctx, &mut memory);
        let image = shown.pointer().drag.expect("the default image");
        assert_eq!((image.width, image.height), (35, 35), "two pages");
        assert_eq!(image.hot, (19, 16));
        // A target of this program asks with the source's own object.
        with_asks(|asks| asks.live.push((42, ctx.shared.borrow().pid)));
        assert_eq!(drag_session_of(&ctx, DATA), Some(42));
        drag_over(42);
        drag_over(41);
        ctx.shared.borrow().gui.shown.set_in_drag(false);
    }

    #[test]
    fn the_default_drag_image_is_a_page_for_each_file() {
        assert_eq!(default_image(&[]), None);
        let one = default_image(&file_entries(&["C:\\a.txt"])).unwrap();
        assert_eq!((one.width, one.height, one.hot), (32, 32, (16, 16)));
        assert_eq!(one.pixels[0], 0, "see-through around the page");
        assert_eq!(one.pixels[(15 * 32 + 16) as usize], 0xFFFF_FFFF, "white in the middle");
        assert_eq!(one.pixels[(16 * 32 + 16) as usize], 0xFFA0_B4C8, "a line of text");
        let five = default_image(&file_entries(&["C:\\1", "C:\\2", "C:\\3", "C:\\4", "C:\\5"])).unwrap();
        assert_eq!((five.width, five.height), (38, 38), "three pages at most");
        assert_eq!(five.pixels[(37 * 38 + 37) as usize], 0xFF2F_7ED8, "the number's badge");
    }

    #[test]
    fn initialize_from_window_without_an_answer_gives_the_default_image() {
        // #710: a window that does not answer DI_GETDRAGIMAGE (a plain
        // one, here 0x40 with no window procedure): the default image of
        // what the data object offers; the drag shows descriptions when
        // the flag was set first.
        let ctx = process(&[]);
        let text: Vec<u8> = "hello\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let offered = vec![(clipboard::CF_UNICODETEXT, text)];
        let handles = globals(&ctx, &offered);
        let mut memory = guest_offering(4, &Log::default(), vec![], COPY, S_OK, offered, Vec::new(), handles);
        memory.write_bytes(0x3000, &IID_IDRAGSOURCEHELPER2).unwrap();
        assert_eq!(create_helper(&ctx, &mut memory, 0, 0x3000, 0x3100), S_OK);
        let source = memory.read_u32(0x3100).unwrap();
        assert_eq!(helper_method(&ctx, &mut memory, "DragSrcHelper_SetFlags", &[source, 1]), S_OK);
        memory.write_u32(0x3300, 5).unwrap();
        let hr = helper_method(&ctx, &mut memory, "DragSrcHelper_InitializeFromWindow", &[source, 0x40, 0x3300, DATA]);
        assert_eq!(hr, S_OK);
        assert!(drag_image_of(&ctx, DATA).is_some());
        assert!(ctx.shared.borrow_mut().ext.get_mut::<Describable>().0.contains(&DATA));
        assert_eq!(helper_method(&ctx, &mut memory, "DragSrcHelper_InitializeFromWindow", &[source, 0x1234, 0x3300, DATA]), E_FAIL, "no such window");
    }

    #[test]
    fn the_drag_image_helper_is_made_by_cocreateinstance() {
        assert_eq!(crate::win32::shell::guid_text(&CLSID_DRAG_DROP_HELPER), "{4657278A-411B-11D2-839A-00C04FD918D0}");
        assert_eq!(crate::win32::shell::guid_text(&IID_IDROPTARGETHELPER), "{4657278B-411B-11D2-839A-00C04FD918D0}");
        assert_eq!(crate::win32::shell::guid_text(&IID_IDRAGSOURCEHELPER), "{DE5BF786-477A-11D2-839D-00C04FD918D0}");
        let ctx = process(&[]);
        let mut memory = guest(4, &Log::default(), vec![], COPY, S_OK, None, 0);
        memory.write_bytes(0x3000, &CLSID_DRAG_DROP_HELPER).unwrap();
        memory.write_bytes(0x3010, &IID_IDROPTARGETHELPER).unwrap();
        let made = crate::win32::com::dispatch(&ctx, &mut memory, "CoCreateInstance", &[0x3000, 0, 1, 0x3010, 0x3020]).unwrap().value;
        assert_eq!(made, S_OK);
        let target = memory.read_u32(0x3020).unwrap();
        assert_ne!(target, 0);
        assert_eq!(helper_method(&ctx, &mut memory, "DropTgtHelper_Show", &[target, 0]), S_OK);
    }
}
