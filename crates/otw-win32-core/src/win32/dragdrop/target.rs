//! Drop targets in this process: the one under the pointer, the calls it hears, RegisterDragDrop and RevokeDragDrop.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::typeinfo::call_method;

// ── Drop targets in this process ─────────────────────────────────────────

/// What takes a drop on a window of this process.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Local {
    #[default]
    None,
    /// The IDropTarget registered for `hwnd` (RegisterDragDrop), at its
    /// whole address.
    Ole { hwnd: u32, target: u64 },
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
/// low half) in a 64-bit one. The target, its vtable and its methods at
/// their whole addresses (a 64-bit program's may be above 4 GiB, #1648).
fn call_with_point(memory: &mut dyn GuestMemory, object: u64, index: u32, before: &[u64], at: (i32, i32), after: &[u32]) -> Option<u32> {
    let point: Vec<u64> = if memory.ptr_size() == 8 {
        vec![u64::from(at.0 as u32) | (u64::from(at.1 as u32) << 32)]
    } else {
        vec![u64::from(at.0 as u32), u64::from(at.1 as u32)]
    };
    let args: Vec<u64> = before.iter().copied().chain(point).chain(after.iter().map(|&a| u64::from(a))).collect();
    call_method(memory, object, index, &args).map(|value| value as u32)
}

/// A drag's calls of one drop target of this process, the effect going
/// in and out through `cell` (a DWORD of this process's memory).
pub(super) struct Calls {
    pub(super) cell: u32,
}

impl Calls {
    /// DragEnter: the effect it chose, None when it refused the drag.
    /// (The data object whole: a 64-bit program's may be above 4 GiB,
    /// #1652.)
    pub(super) fn enter(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, local: Local, data: impl Into<u64>, keys: u32, at: (i32, i32), allowed: u32) -> Option<u32> {
        match local {
            Local::None => Some(DROPEFFECT_NONE),
            Local::Files { .. } => Some(DROPEFFECT_COPY & allowed),
            Local::Ole { target, .. } => {
                let _ = memory.write_u32(self.cell, allowed);
                let hr = call_with_point(memory, target, 3, &[data.into(), keys.into()], at, &[self.cell]).unwrap_or(E_INVALIDARG);
                let _ = ctx;
                (hr == S_OK).then(|| memory.read_u32(self.cell).unwrap_or(0) & allowed)
            }
        }
    }

    pub(super) fn over(&self, memory: &mut dyn GuestMemory, local: Local, keys: u32, at: (i32, i32), allowed: u32) -> u32 {
        match local {
            Local::None => DROPEFFECT_NONE,
            Local::Files { .. } => DROPEFFECT_COPY & allowed,
            Local::Ole { target, .. } => {
                let _ = memory.write_u32(self.cell, allowed);
                call_with_point(memory, target, 4, &[keys.into()], at, &[self.cell]);
                memory.read_u32(self.cell).unwrap_or(0) & allowed
            }
        }
    }

    pub(super) fn leave(&self, memory: &mut dyn GuestMemory, local: Local) {
        if let Local::Ole { target, .. } = local {
            call_method(memory, target, 5, &[]);
        }
    }

    /// Drop: (its HRESULT, the effect).
    pub(super) fn drop(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, local: Local, data: impl Into<u64>, files: &dyn Fn(&mut dyn GuestMemory) -> Vec<String>, keys: u32, at: (i32, i32), allowed: u32) -> (u32, u32) {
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
                let hr = call_with_point(memory, target, 6, &[data.into(), keys.into()], at, &[self.cell]).unwrap_or(E_INVALIDARG);
                (hr, memory.read_u32(self.cell).unwrap_or(0) & allowed)
            }
        }
    }
}

/// The files a data object of this process offers (its CF_HDROP).
pub(super) fn object_files(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: u64) -> Vec<String> {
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
pub(super) fn object_has_files(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: u64) -> bool {
    let layout = OleLayout::of(memory);
    let Some(format) = ctx.shared.borrow_mut().heap.alloc(32) else { return false };
    let _ = memory.write_bytes(format, &layout.formatetc(CF_HDROP, TYMED_HGLOBAL));
    let offered = com_call(memory, data, 5, &[format]) == Some(S_OK);
    ctx.shared.borrow_mut().heap.free(format);
    offered
}

// ── RegisterDragDrop ─────────────────────────────────────────────────────

/// RegisterDragDrop(window, target): the target kept (and held) for the
/// drops on the window, once per window; the target whole.
pub fn register(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, target: u64) -> u32 {
    if target == 0 {
        return E_INVALIDARG;
    }
    if !crate::win32::user::is_window(ctx, hwnd) {
        return 0x8004_0102; // DRAGDROP_E_INVALIDHWND
    }
    if ctx.shared.borrow().clipboard.drop_targets.contains_key(&hwnd) {
        return 0x8004_0101; // DRAGDROP_E_ALREADYREGISTERED
    }
    call_method(memory, target, 1, &[]);
    ctx.shared.borrow_mut().clipboard.drop_targets.insert(hwnd, target);
    S_OK
}

/// RevokeDragDrop(window): its target let go of.
pub fn revoke(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> u32 {
    let target = ctx.shared.borrow_mut().clipboard.drop_targets.remove(&hwnd);
    match target {
        Some(target) => {
            call_method(memory, target, 2, &[]);
            S_OK
        }
        None => 0x8004_0100, // DRAGDROP_E_NOTREGISTERED
    }
}
