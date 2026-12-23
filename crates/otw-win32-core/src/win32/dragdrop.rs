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

mod shell;
mod describe;
mod wire;
mod target;
mod drag;
mod asks;
mod served;
mod helper;

pub use self::{shell::*, describe::*, wire::*, target::*, drag::*, served::*, helper::*};
use self::asks::*;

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
/// DoDragDrop's answer when a WM_QUIT ends the drag (#1696).
pub const E_FAIL: u32 = 0x8000_4005;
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

#[cfg(test)]
mod tests;
