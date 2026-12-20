//! Dropped files: `CF_HDROP`, WM_DROPFILES and the DragQuery functions.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub const WM_DROPFILES: u32 = 0x0233;
pub const WS_EX_ACCEPTFILES: u32 = 0x0000_0010;

/// A DROPFILES block (CF_HDROP's data, WM_DROPFILES's handle): the
/// header { pFiles, pt, fNC, fWide }, then each name NUL-terminated and
/// one more NUL; UTF-16 names when `wide`.
pub fn dropfiles(paths: &[&str], point: (i32, i32), wide: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for value in [20u32, point.0 as u32, point.1 as u32, 0, wide as u32] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    for path in paths {
        if wide {
            out.extend(path.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()));
        } else {
            let units: Vec<u16> = path.encode_utf16().collect();
            out.extend(crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, &units).into_iter().chain([0]));
        }
    }
    out.extend_from_slice(if wide { &[0, 0] } else { &[0] });
    out
}

/// The file names in a DROPFILES block, as UTF-16, and where it was
/// dropped.
pub fn dropped_files(bytes: &[u8]) -> (Vec<Vec<u16>>, (i32, i32)) {
    let u32_at = |i: usize| bytes.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0);
    let (offset, x, y, wide) = (u32_at(0) as usize, u32_at(4) as i32, u32_at(8) as i32, u32_at(16) != 0);
    let mut names = Vec::new();
    let mut at = offset;
    while at < bytes.len() {
        let name: Vec<u16> = if wide {
            bytes[at..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|u| *u != 0).collect()
        } else {
            crate::win32::unicode::ansi_to_wide(&text_of(&bytes[at..]))
        };
        if name.is_empty() {
            break;
        }
        at += if wide { 2 * (name.len() + 1) } else { text_of(&bytes[at..]).len() + 1 };
        names.push(name);
    }
    (names, (x, y))
}

/// DragQueryFile(drop, index, buffer, size): with index 0xFFFFFFFF the
/// number of files; with no buffer the length of name `index`; else that
/// name copied (cut to fit), and its length. DragQueryFileA gives it in
/// the ANSI code page, a character it lacks as its best fit (ż as 'z' in
/// 1252) or '?', as Windows converts it (#716).
pub fn drag_query_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, drop: u32, index: u32, buffer: u32, size: u32, wide: bool) -> u32 {
    let Some(bytes) = global_bytes(ctx, memory, drop) else { return 0 };
    let (names, _) = dropped_files(&bytes);
    if index == u32::MAX {
        return names.len() as u32;
    }
    let Some(name) = names.get(index as usize) else { return 0 };
    let text: Vec<u8> = if wide { Vec::new() } else { crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, name) };
    let length = if wide { name.len() } else { text.len() };
    if buffer == 0 {
        return length as u32;
    }
    if size == 0 {
        return 0;
    }
    let copied = length.min(size as usize - 1);
    if wide {
        crate::win32::unicode::write_wide(memory, buffer, &name[..copied], true);
    } else {
        let _ = write_cstr(memory, buffer, &text[..copied]);
    }
    copied as u32
}

/// DragQueryPoint(drop, &point): where the files were dropped, in the
/// window's client area; whether that was in it.
pub fn drag_query_point(ctx: &ApiContext, memory: &mut dyn GuestMemory, drop: u32, point: u32) -> u32 {
    let Some(bytes) = global_bytes(ctx, memory, drop) else { return 0 };
    let (_, (x, y)) = dropped_files(&bytes);
    let _ = memory.write_u32(point, x as u32);
    let _ = memory.write_u32(point + 4, y as u32);
    (bytes.get(12..16) == Some(&[0, 0, 0, 0])) as u32
}

/// DragAcceptFiles(window, accept): its WS_EX_ACCEPTFILES.
pub fn drag_accept_files(ctx: &ApiContext, hwnd: u32, accept: bool) {
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        if accept {
            window.ex_style |= WS_EX_ACCEPTFILES;
        } else {
            window.ex_style &= !WS_EX_ACCEPTFILES;
        }
    }
}

/// The window of this process that takes files dropped on `hwnd`: it,
/// or the nearest window it is inside that accepts files
/// (DragAcceptFiles).
pub fn drop_target(ctx: &ApiContext, hwnd: u32) -> Option<u32> {
    let shared = ctx.shared.borrow();
    let mut at = hwnd;
    for _ in 0..64 {
        let window = shared.gui.window(at)?;
        if window.ex_style & WS_EX_ACCEPTFILES != 0 {
            return Some(at);
        }
        at = window.parent;
    }
    None
}

/// Files dropped on `hwnd` at `point` (its client coordinates), as the
/// shell does for a program that takes them the old way: WM_DROPFILES
/// posted to the window that accepts them, with a DROPFILES block it
/// gives back with DragFinish. False when no window there takes files.
pub fn drop_files(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, paths: &[&str], point: (i32, i32)) -> bool {
    let Some(target) = drop_target(ctx, hwnd) else { return false };
    let bytes = dropfiles(paths, point, true);
    let Some(handle) = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32) else { return false };
    if memory.write_bytes(handle, &bytes).is_none() {
        return false;
    }
    crate::win32::user::post(ctx, target, WM_DROPFILES, handle, 0);
    true
}

// ── USER32 API ───────────────────────────────────────────────────────────
