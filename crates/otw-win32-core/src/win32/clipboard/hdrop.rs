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

/// Where a DROPFILES block says the files were dropped, and whether that
/// was outside the client area (fNC). A block whose pFiles' low word is 8
/// has the Win16-era header { WORD pFiles; POINTS pt; WORD fNC } (its
/// list still at the whole DWORD pFiles); else the point is the DWORDs at
/// 4 and 8 and fNC the DWORD at 12, as measured on Windows (xmsg1537.c
/// round 1585, runs 51324763615 and 51325287451, #1585).
pub fn drop_point(bytes: &[u8]) -> ((i32, i32), bool) {
    let u32_at = |i: usize| bytes.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0);
    let i16_at = |i: usize| bytes.get(i..i + 2).map(|b| i16::from_le_bytes([b[0], b[1]])).unwrap_or(0);
    // (An fNC past a short block's end: Windows read the heap after it,
    // not 0, in round 1565's 8-byte block: outside, as it answered.)
    let set = |at: usize, size: usize| bytes.get(at..at + size).map_or(true, |b| b.iter().any(|&x| x != 0));
    if u32_at(0) & 0xFFFF == 8 {
        return ((i32::from(i16_at(2)), i32::from(i16_at(4))), set(6, 2));
    }
    ((u32_at(4) as i32, u32_at(8) as i32), set(12, 4))
}

/// The file names in a DROPFILES block, as UTF-16, and where it was
/// dropped. The list starts at pFiles; it is UTF-16 only when pFiles is 20
/// (the header's size) and fWide is not 0: Windows reads every other list
/// as ANSI, a wide one with filler before it too, in any process (#1585,
/// #1565). A list at or past the block's end has no names.
pub fn dropped_files(bytes: &[u8]) -> (Vec<Vec<u16>>, (i32, i32)) {
    let u32_at = |i: usize| bytes.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0);
    let (offset, wide) = (u32_at(0) as usize, u32_at(0) == 20 && u32_at(16) != 0);
    let ((x, y), _) = drop_point(bytes);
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
/// number of files; with no buffer or a room of 0 the length of name
/// `index` (in the form asked, nothing written); else as much of it as
/// fits with its zero, and the count copied (a room of 1: only the zero,
/// 0). A name past the last: 0, nothing written. DragQueryFileA gives it
/// in the ANSI code page, a character it lacks as its best fit (ż as 'z'
/// in 1252) or '?', as Windows converts it (#716; round 1585, #1585).
pub fn drag_query_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, drop: u32, index: u32, buffer: u32, size: u32, wide: bool) -> u32 {
    drag_query_file_at(ctx, memory, drop, index, u64::from(buffer), size, wide)
}

/// [`drag_query_file`] into a buffer at a whole address: a 64-bit
/// program's above 4 GiB was written at its low half, one whose low half
/// is 0 was none (#2028).
pub fn drag_query_file_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, drop: u32, index: u32, buffer: u64, size: u32, wide: bool) -> u32 {
    let Some(bytes) = global_bytes(ctx, memory, drop) else { return 0 };
    let (names, _) = dropped_files(&bytes);
    if index == u32::MAX {
        return names.len() as u32;
    }
    let Some(name) = names.get(index as usize) else { return 0 };
    let text: Vec<u8> = if wide { Vec::new() } else { crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, name) };
    let length = if wide { name.len() } else { text.len() };
    if buffer == 0 || size == 0 {
        return length as u32;
    }
    let copied = length.min(size as usize - 1);
    if wide {
        crate::win32::unicode::write_wide_at(memory, buffer, &name[..copied], true);
    } else {
        let _ = memory.write_bytes_at(buffer, &[&text[..copied], &[0]].concat());
    }
    copied as u32
}

/// DragQueryPoint(drop, &point): where the files were dropped, in the
/// window's client area; whether that was in it (fNC 0). The POINT at
/// its whole address (#2084).
pub fn drag_query_point(ctx: &ApiContext, memory: &mut dyn GuestMemory, drop: u32, point: u64) -> u32 {
    let Some(bytes) = global_bytes(ctx, memory, drop) else { return 0 };
    let ((x, y), outside) = drop_point(&bytes);
    let _ = crate::win32::GuestMemoryAt::write_u32_at(memory, point, x as u32);
    let _ = crate::win32::GuestMemoryAt::write_u32_at(memory, point + 4, y as u32);
    u32::from(!outside)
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
