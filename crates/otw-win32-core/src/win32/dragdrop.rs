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
//! COM would call back into the source; the copy answers the same).
//!
//! Over the shell (its folder window, the desktop) the shell is the
//! target: it takes files (`CF_HDROP`) as Explorer does, moving them by
//! default, copying with Ctrl, linking with Ctrl+Shift or Alt
//! ([`shell_effect`]); the drop is handed to the desktop
//! ([`take_shell_drops`]). A drag the shell starts (files from its folder
//! window) ends in a program with [`DROP_FILES`].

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
// Unit tests run in parallel: each thread its own.
#[cfg(any(test, feature = "testing"))]
thread_local! {
    static TEST_SCREEN: Mutex<Option<Screen>> = const { Mutex::new(None) };
    static TEST_SHELL_DROPS: Mutex<Vec<ShellDrop>> = const { Mutex::new(Vec::new()) };
}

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

/// The files a drag carries (its CF_HDROP), as paths.
pub fn files_of(entries: &[(ClipFormat, Vec<u8>)]) -> Vec<String> {
    entries
        .iter()
        .find(|(f, _)| *f == ClipFormat::Standard(CF_HDROP))
        .map(|(_, bytes)| clipboard::dropped_files(bytes).0.iter().map(|name| String::from_utf16_lossy(name)).collect())
        .unwrap_or_default()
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

/// The files the shell's folder window dropped on a program's window
/// `hwnd` (top-level) of process `pid` at (x, y): sent to it, not waited
/// for (the desktop is not a program that can wait).
pub fn send_files(pid: u32, hwnd: u32, at: (i32, i32), keys: u32, paths: &[&str]) {
    use crate::win32::xmsg::{deliver_to, Kind, Message};
    let entries = file_entries(paths);
    let payload = Payload { session: 0, at, keys, allowed: DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK, entries }.encode();
    deliver_to(pid, Message { id: 0, from: 0, thread: 0, hwnd, message: DROP_FILES, wparam: payload.len() as u32, lparam: 1, wide: true, kind: Kind::Notify, data: Some(payload) });
}

/// What Explorer's data object offers for files: CF_HDROP, and the first
/// one's name (`FileNameW`, `FileName`) for programs that look for those.
pub fn file_entries(paths: &[&str]) -> Vec<(ClipFormat, Vec<u8>)> {
    let mut entries = vec![(ClipFormat::Standard(CF_HDROP), clipboard::dropfiles(paths, (0, 0), true))];
    if let Some(first) = paths.first() {
        let wide: Vec<u8> = first.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
        let ansi: Vec<u8> = crate::win32::unicode::string_to_ansi(first).into_iter().chain([0]).collect();
        entries.push((ClipFormat::Named("FileNameW".into()), wide));
        entries.push((ClipFormat::Named("FileName".into()), ansi));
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
            self.copy = Some(clipboard::read_object(ctx, memory, self.data));
        }
        self.copy.clone().unwrap_or_default()
    }

    fn payload(&self, entries: Vec<(ClipFormat, Vec<u8>)>) -> Payload {
        Payload { session: self.session, at: self.at, keys: self.keys, allowed: self.allowed, entries }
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
                let effect = send_remote(ctx, memory, pid, hwnd, DRAG_ENTER, &self.payload(entries));
                self.current = Current::Remote { pid, hwnd };
                self.effect = effect.filter(|&e| e != NO_TARGET).unwrap_or(0) & self.allowed;
            }
            Under::Shell => {
                let entries = self.copy(ctx, memory);
                self.current = if files_of(&entries).is_empty() { Current::None } else { Current::Shell };
                self.effect = shell_effect(self.keys, self.allowed);
            }
        }
    }

    fn over(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        match self.current {
            Current::None | Current::Local(Local::None) => {}
            Current::Local(local) => self.effect = self.calls.over(memory, local, self.keys, self.at, self.allowed),
            Current::Remote { pid, hwnd } => {
                let effect = send_remote(ctx, memory, pid, hwnd, DRAG_OVER, &self.payload(Vec::new()));
                self.effect = effect.filter(|&e| e != NO_TARGET).unwrap_or(0) & self.allowed;
            }
            Current::Shell => self.effect = shell_effect(self.keys, self.allowed),
        }
    }

    fn leave(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        match std::mem::replace(&mut self.current, Current::None) {
            Current::Local(local) => self.calls.leave(memory, local),
            Current::Remote { pid, hwnd } => {
                send_remote(ctx, memory, pid, hwnd, DRAG_LEAVE, &self.payload(Vec::new()));
            }
            Current::None | Current::Shell => {}
        }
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

    /// The drag ends with the source's answer `result`: a drop the target
    /// would take is dropped, anything else left.
    fn end(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, result: u32) {
        self.done = true;
        self.result = result;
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
                let effect = send_remote(ctx, memory, pid, hwnd, DRAG_DROP, &self.payload(Vec::new()));
                self.effect = effect.filter(|&e| e != NO_TARGET).unwrap_or(0) & self.allowed;
            }
            Current::Shell => {
                let entries = self.copy(ctx, memory);
                let effect = shell_effect(self.keys, self.allowed);
                with_shell_drops(|drops| drops.push(ShellDrop { at: self.at, keys: self.keys, effect, entries }));
                self.effect = effect;
            }
            Current::None => {}
        }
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
    };
    // As ole32's drag loop has the mouse captured: every input is the
    // drag's (the desktop gives the program all of it meanwhile).
    let saved = {
        let shared = ctx.shared.borrow();
        shared.gui.shown.set_in_drag(true);
        shared.gui.shown.cursor_handle()
    };
    let mut quiet = 0;
    while !drag.done {
        drag.step(ctx, memory);
        if drag.done {
            break;
        }
        match crate::win32::user::next_raw_input(ctx, memory) {
            Some(RawInput::Key { vk: 0x1B, down: true, .. }) => drag.escape = true,
            Some(_) => {}
            // No more input (the program is ending, or a script ran out):
            // as if Esc were pressed; a source that goes on is cancelled.
            None => {
                quiet += 1;
                drag.escape = true;
                if quiet > 1 || memory.stopping() {
                    drag.end(ctx, memory, DRAGDROP_S_CANCEL);
                    break;
                }
            }
        }
        let shared = ctx.shared.borrow();
        drag.at = shared.gui.cursor;
        drag.keys = key_state(&shared.gui.keys);
    }
    {
        let shared = ctx.shared.borrow();
        shared.gui.shown.set_in_drag(false);
        shared.gui.shown.set_cursor_handle(saved);
        shared.gui.shown.mark_layer_changed();
    }
    ctx.shared.borrow_mut().heap.free(cell);
    let _ = memory.write_u32(effect_out, drag.effect);
    if trace() {
        eprintln!("[dragdrop] DoDragDrop ends {:#x}, effect {:#x}", drag.result, drag.effect);
    }
    drag.result
}

/// Send a drag message to process `pid`'s window `hwnd` and wait (here:
/// a modal loop cannot come off the CPU) for its target's answer. None
/// when it did not answer.
fn send_remote(ctx: &ApiContext, memory: &mut dyn GuestMemory, pid: u32, hwnd: u32, message: u32, payload: &Payload) -> Option<u32> {
    use crate::win32::xmsg::{abandon, deliver_to, take_answer, Kind, Message};
    let me = ctx.shared.borrow().pid;
    let thread = memory.current_thread();
    let bytes = payload.encode();
    if !crate::win32::kobj::with(|k| k.answers(pid)) {
        return None;
    }
    let id = deliver_to(pid, Message { id: 0, from: me, thread, hwnd, message, wparam: bytes.len() as u32, lparam: 1, wide: true, kind: Kind::Sent, data: Some(bytes) });
    let since = crate::win32::clock::uptime_us();
    loop {
        crate::win32::user::deliver_sent(ctx, memory);
        if let Some(reply) = take_answer(id) {
            return Some(reply.result);
        }
        let waited = crate::win32::clock::uptime_us().saturating_sub(since) / 1000;
        if memory.stopping() || !crate::win32::kobj::with(|k| k.answers(pid)) || waited >= REMOTE_WAIT_MS {
            abandon(pid, id);
            return None;
        }
        memory.pump(true);
    }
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
    objects: std::collections::HashMap<u32, (u32, Vec<(ClipFormat, Vec<u8>)>)>,
}

/// An IDataObject (`DropData_`) offering `entries`, with one reference.
pub fn snapshot_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, entries: Vec<(ClipFormat, Vec<u8>)>) -> u32 {
    let object = crate::win32::ole::com_object_of(ctx, memory, DATA_METHODS, "DropData_", 0);
    if object != 0 {
        ctx.shared.borrow_mut().ext.get_mut::<Snapshots>().objects.insert(object, (1, entries));
    }
    object
}

/// The bytes of format `cf` a snapshot offers (with the text and DIB
/// forms Windows makes of each other).
fn snapshot_bytes(ctx: &ApiContext, object: u32, cf: u32) -> Option<Vec<u8>> {
    let format = clipboard::format_of(ctx, cf);
    let entries = ctx.shared.borrow_mut().ext.get_mut::<Snapshots>().objects.get(&object)?.1.clone();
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
                Some((refs, _)) => {
                    *refs += 1;
                    *refs
                }
                None => 0,
            }
        }
        "Release" => {
            let gone = {
                let mut shared = ctx.shared.borrow_mut();
                let objects = &mut shared.ext.get_mut::<Snapshots>().objects;
                match objects.get_mut(&this) {
                    Some((refs, _)) => {
                        *refs = refs.saturating_sub(1);
                        let left = *refs;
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
            let Some(bytes) = snapshot_bytes(ctx, this, cf) else { return DV_E_FORMATETC };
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
            if let Some((_, entries)) = ctx.shared.borrow_mut().ext.get_mut::<Snapshots>().objects.get_mut(&this) {
                entries.retain(|(f, _)| *f != format);
                entries.push((format, bytes));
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
            let formats: Vec<ClipFormat> = ctx.shared.borrow_mut().ext.get_mut::<Snapshots>().objects.get(&this).map(|(_, e)| e.iter().map(|(f, _)| f.clone()).collect()).unwrap_or_default();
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
    }

    // The objects: an IDropSource, an IDropTarget and an IDataObject, each
    // with its vtable after it; method i of each at BASE + i.
    const SOURCE: u32 = 0x5000;
    const TARGET: u32 = 0x6000;
    const DATA: u32 = 0x7000;
    const ENUM: u32 = 0x7800;
    const SOURCE_CODE: u64 = 0x9000;
    const TARGET_CODE: u64 = 0x9100;
    const DATA_CODE: u64 = 0x9200;
    const ENUM_CODE: u64 = 0x9300;

    fn objects(memory: &mut dyn GuestMemory) {
        let size = memory.ptr_size();
        for (object, base) in [(SOURCE, SOURCE_CODE), (TARGET, TARGET_CODE), (DATA, DATA_CODE), (ENUM, ENUM_CODE)] {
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
        let log = log.clone();
        let mut answers = answers.into_iter();
        let x64 = ptr == 8;
        let layout = OleLayout { x64 };
        let mut enumerated = false;
        let mut memory = Guest {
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
                    // IDataObject::GetData(format, medium).
                    0x9203 => {
                        let (cf, _) = layout.read_formatetc(bytes, args[1] as u32);
                        match (&files, cf) {
                            (Some(block), CF_HDROP) => {
                                bytes.write_bytes(handle, block);
                                layout.write_medium(bytes, args[2] as u32, 1, handle);
                                0
                            }
                            _ => DV_E_FORMATETC as u64,
                        }
                    }
                    // QueryGetData(format).
                    0x9205 => {
                        let (cf, _) = layout.read_formatetc(bytes, args[1] as u32);
                        if files.is_some() && cf == CF_HDROP { 0 } else { DV_E_FORMATETC as u64 }
                    }
                    // EnumFormatEtc(direction, &enumerator).
                    0x9208 => {
                        bytes.write_ptr(args[2] as u32, u64::from(ENUM));
                        0
                    }
                    // IEnumFORMATETC::Next(1, format, &fetched): CF_HDROP once.
                    0x9303 => {
                        if enumerated || files.is_none() {
                            bytes.write_u32(args[3] as u32, 0);
                            return 1;
                        }
                        enumerated = true;
                        bytes.write_bytes(args[2] as u32, &layout.formatetc(CF_HDROP, 1));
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
        let ctx = process(&[RawInput::Key { vk: 0x10, down: true, ch: None }, RawInput::Key { vk: 0x1B, down: true, ch: None }]);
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
        // Text alone is no drop on the shell.
        let log = Log::default();
        let ctx = process(&[]);
        publish_screen(Screen { views: Vec::new(), shell: ShellPlaces { desktop: true, ..Default::default() } });
        let mut memory = guest(4, &log, vec![DRAGDROP_S_DROP], COPY, S_OK, None, 0);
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
}
