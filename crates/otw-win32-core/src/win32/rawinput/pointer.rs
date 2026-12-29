//! The pointer API for a mouse (#1612). The mouse is pointer 1, of type
//! PT_MOUSE, whether or not the process turned EnableMouseInPointer on;
//! once it did, its mouse messages in a window's client area come as
//! WM_POINTERUPDATE, WM_POINTERDOWN, WM_POINTERUP and WM_POINTERWHEEL
//! (WM_POINTERLEAVE when the pointer leaves the window), each a frame
//! GetPointerInfo describes while the thread handles it, and
//! DefWindowProc makes the mouse message of it. As Windows Server 2025
//! and 2022 answered `raw1612.c ptr` (runs 51596692433, 51597695332:
//! `testdata/raw1612-ptr-*-windows.txt`). The mouse is no pointer device
//! (GetPointerDevices lists none); there is no pen or touch.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, VecDeque};

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt, GuestMessage, SharedState};

#[cfg(test)]
#[path = "pointer_tests.rs"]
mod tests;

pub const WM_POINTERUPDATE: u32 = 0x0245;
pub const WM_POINTERDOWN: u32 = 0x0246;
pub const WM_POINTERUP: u32 = 0x0247;
pub const WM_POINTERLEAVE: u32 = 0x024A;
pub const WM_POINTERWHEEL: u32 = 0x024E;
pub const WM_POINTERHWHEEL: u32 = 0x024F;

/// The mouse's pointer id, and its type (PT_MOUSE).
pub const MOUSE_ID: u32 = 1;
pub const PT_MOUSE: u32 = 4;
/// POINTER_INFO.sourceDevice of the mouse's frames.
pub const MOUSE_SOURCE: u32 = u32::MAX;

/// POINTER_FLAGS.
pub const INRANGE: u32 = 0x2;
pub const INCONTACT: u32 = 0x4;
pub const FIRSTBUTTON: u32 = 0x10;
pub const SECONDBUTTON: u32 = 0x20;
pub const THIRDBUTTON: u32 = 0x40;
pub const PRIMARY: u32 = 0x2000;
pub const DOWN: u32 = 0x1_0000;
pub const UPDATE: u32 = 0x2_0000;
pub const UP: u32 = 0x4_0000;
pub const WHEEL: u32 = 0x8_0000;
pub const HWHEEL: u32 = 0x10_0000;

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_NO_DATA: u32 = 232;
/// GetPointerDevices with a buffer and no device (Windows' answer).
const ERROR_NO_POINTER_DEVICES: u32 = 15299;

/// One pointer frame: what POINTER_INFO says of it, and the mouse
/// message DefWindowProc makes of its pointer message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub id: u32,
    pub flags: u32,
    pub hwnd: u32,
    pub at: (i32, i32),
    pub time: u32,
    pub keys: u32,
    pub data: i32,
    /// POINTER_BUTTON_CHANGE_TYPE: 1 the first button pressed, 2 released,
    /// 3 and 4 the second's, 5 and 6 the third's.
    pub change: u32,
    pub legacy: Option<GuestMessage>,
}

#[derive(Debug, Default)]
pub struct State {
    /// What EnableMouseInPointer settled (the first call does: another
    /// answer after it is ERROR_ACCESS_DENIED).
    pub mouse_in_pointer: Option<bool>,
    /// The frames of the pointer messages queued, oldest first.
    frames: VecDeque<Frame>,
    /// The frame of the pointer message each thread took last.
    current: HashMap<u32, Frame>,
    next: u32,
    /// The window the pointer was over, for WM_POINTERLEAVE.
    over: u32,
    last: Option<Frame>,
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "IsMouseInPointerEnabled" => 0,
        "EnableMouseInPointer" | "SkipPointerFrameMessages" => 1,
        "GetPointerType" | "GetPointerInfo" | "GetPointerPenInfo" | "GetPointerTouchInfo" | "GetPointerDevices" | "GetPointerDevice" => 2,
        "GetPointerFrameInfo" | "GetPointerInfoHistory" | "GetPointerFrameTouchInfo" | "GetPointerFramePenInfo" | "GetPointerTouchInfoHistory"
        | "GetPointerPenInfoHistory" | "GetPointerDeviceRects" | "GetPointerDeviceProperties" | "GetPointerInputTransform" => 3,
        "GetPointerFrameInfoHistory" | "GetPointerFrameTouchInfoHistory" | "GetPointerFramePenInfoHistory" => 4,
        _ => return None,
    })
}

fn fail(ctx: &ApiContext, code: u32) -> u32 {
    ctx.shared.borrow_mut().last_error = code;
    0
}

/// The pointer messages' frame the calling thread handles, if `id` is the
/// mouse's.
fn frame(ctx: &ApiContext, memory: &dyn GuestMemory, id: u32) -> Option<Frame> {
    if id != MOUSE_ID {
        return None;
    }
    ctx.shared.borrow().rawinput.pointer.current.get(&memory.current_thread()).copied()
}

/// A length in HIMETRIC (0.01 mm) of `pixels` at 96 dots an inch, to the
/// nearest (303 is 8017, 252 is 6668, as Windows gave them).
pub fn himetric(pixels: i32) -> i32 {
    ((i64::from(pixels) * 2540 * 2 + 96) / (96 * 2)) as i32
}

/// POINTER_INFO (88 bytes in a 32-bit process, 96 in a 64-bit one).
pub fn info_bytes(frame: &Frame, x64: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(96);
    let ptr = |out: &mut Vec<u8>, value: u32| {
        if x64 {
            out.extend_from_slice(&(value as i32 as i64 as u64).to_le_bytes());
        } else {
            out.extend_from_slice(&value.to_le_bytes());
        }
    };
    for value in [PT_MOUSE, MOUSE_ID, frame.id, frame.flags] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    ptr(&mut out, MOUSE_SOURCE);
    if x64 {
        out.extend_from_slice(&u64::from(frame.hwnd).to_le_bytes());
    } else {
        out.extend_from_slice(&frame.hwnd.to_le_bytes());
    }
    let (x, y) = frame.at;
    for _ in 0..2 {
        for value in [x, y, himetric(x), himetric(y)] {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
    for value in [frame.time, 1, frame.data as u32, frame.keys] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    // (PerformanceCount: when it came, in the frame's own count.)
    out.extend_from_slice(&(u64::from(frame.time) * 10_000).to_le_bytes());
    out.extend_from_slice(&frame.change.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out
}

fn write_info(memory: &mut dyn GuestMemory, at: u64, frame: &Frame, size: usize) {
    let mut bytes = info_bytes(frame, memory.ptr_size() == 8);
    bytes.resize(size.max(bytes.len()), 0);
    let _ = memory.write_bytes_at(at, &bytes);
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> Option<ApiOutcome> {
    let a = |i: usize| args.get(i).copied().unwrap_or(0);
    // (Pointers whole: a 64-bit program's may be above 4 GiB, #2246.)
    let at = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let x64 = memory.ptr_size() == 8;
    let info = if x64 { 96 } else { 88 };
    // POINTER_TOUCH_INFO and POINTER_PEN_INFO: POINTER_INFO and more.
    let (touch, pen) = if x64 { (144, 120) } else { (136, 112) };
    let value = match name {
        "EnableMouseInPointer" => {
            let mut shared = ctx.shared.borrow_mut();
            let wanted = a(0) != 0;
            match shared.rawinput.pointer.mouse_in_pointer {
                Some(set) if set != wanted => {
                    shared.last_error = ERROR_ACCESS_DENIED;
                    0
                }
                _ => {
                    shared.rawinput.pointer.mouse_in_pointer = Some(wanted);
                    1
                }
            }
        }
        "IsMouseInPointerEnabled" => u32::from(ctx.shared.borrow().rawinput.pointer.mouse_in_pointer == Some(true)),
        // (id, &type): the mouse is pointer 1, even outside a frame.
        "GetPointerType" => {
            if a(0) != MOUSE_ID || at(1) == 0 {
                return Some(ApiOutcome::new(fail(ctx, ERROR_INVALID_PARAMETER), count));
            }
            let _ = memory.write_u32_at(at(1), PT_MOUSE);
            1
        }
        // (id, &info): the frame's (a pen's or touch's for the mouse too:
        // Windows answers TRUE, the rest of the structure 0).
        "GetPointerInfo" | "GetPointerPenInfo" | "GetPointerTouchInfo" => match frame(ctx, memory, a(0)) {
            Some(f) if at(1) != 0 => {
                write_info(memory, at(1), &f, if name == "GetPointerInfo" { info } else if name == "GetPointerPenInfo" { pen } else { touch });
                1
            }
            _ => fail(ctx, ERROR_INVALID_PARAMETER),
        },
        // (id, &count, infos) and their histories: the frame is the
        // mouse alone, its history the one entry.
        "GetPointerFrameInfo" | "GetPointerInfoHistory" | "GetPointerFrameTouchInfo" | "GetPointerFramePenInfo" | "GetPointerTouchInfoHistory"
        | "GetPointerPenInfoHistory" => {
            let size = if name.contains("Touch") { touch } else if name.contains("Pen") { pen } else { info };
            let Some(f) = frame(ctx, memory, a(0)) else { return Some(ApiOutcome::new(fail(ctx, ERROR_INVALID_PARAMETER), count)) };
            if at(1) == 0 {
                return Some(ApiOutcome::new(fail(ctx, ERROR_INVALID_PARAMETER), count));
            }
            if at(2) != 0 {
                if memory.read_u32_at(at(1)).unwrap_or(0) == 0 {
                    return Some(ApiOutcome::new(fail(ctx, ERROR_INVALID_PARAMETER), count));
                }
                write_info(memory, at(2), &f, size);
            }
            let _ = memory.write_u32_at(at(1), 1);
            1
        }
        // (id, &entries, &pointers, infos).
        "GetPointerFrameInfoHistory" | "GetPointerFrameTouchInfoHistory" | "GetPointerFramePenInfoHistory" => {
            let size = if name.contains("Touch") { touch } else if name.contains("Pen") { pen } else { info };
            let Some(f) = frame(ctx, memory, a(0)) else { return Some(ApiOutcome::new(fail(ctx, ERROR_INVALID_PARAMETER), count)) };
            if at(1) == 0 || at(2) == 0 {
                return Some(ApiOutcome::new(fail(ctx, ERROR_INVALID_PARAMETER), count));
            }
            if at(3) != 0 {
                write_info(memory, at(3), &f, size);
            }
            let _ = memory.write_u32_at(at(1), 1);
            let _ = memory.write_u32_at(at(2), 1);
            1
        }
        // (id, history, &transform): a mouse's frame has none.
        "GetPointerInputTransform" => fail(ctx, if frame(ctx, memory, a(0)).is_some() { ERROR_NO_DATA } else { ERROR_INVALID_PARAMETER }),
        "SkipPointerFrameMessages" => match frame(ctx, memory, a(0)) {
            Some(_) => 1,
            None => fail(ctx, ERROR_ACCESS_DENIED),
        },
        // (&count, devices): no pointer device.
        "GetPointerDevices" => {
            if at(0) == 0 {
                fail(ctx, ERROR_INVALID_PARAMETER)
            } else if at(1) != 0 {
                fail(ctx, ERROR_NO_POINTER_DEVICES)
            } else {
                let _ = memory.write_u32_at(at(0), 0);
                1
            }
        }
        "GetPointerDevice" | "GetPointerDeviceProperties" => fail(ctx, if a(0) == 0 { ERROR_INVALID_PARAMETER } else { ERROR_INVALID_HANDLE }),
        // (device, &device rect, &display rect): the mouse's frames' device
        // is the screen, in HIMETRIC and in pixels.
        "GetPointerDeviceRects" => {
            if a(0) != MOUSE_SOURCE || at(1) == 0 || at(2) == 0 {
                return Some(ApiOutcome::new(fail(ctx, ERROR_INVALID_PARAMETER), count));
            }
            let (w, h) = ctx.shared.borrow().gui.screen;
            let _ = crate::win32::gdi::write_rect_at(memory, at(1), crate::win32::gfx::Rect { left: 0, top: 0, right: himetric(w), bottom: himetric(h) });
            let _ = crate::win32::gdi::write_rect_at(memory, at(2), crate::win32::gfx::Rect { left: 0, top: 0, right: w, bottom: h });
            1
        }
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

/// The pointer message (and frame) for a mouse message `legacy` of a
/// window's client area, at screen point `at`, in a process that turned
/// EnableMouseInPointer on: the messages to queue in its place (a
/// WM_POINTERLEAVE to the window the pointer left first). Others, and
/// any message of a process that did not, as they are.
pub fn messages(shared: &mut SharedState, legacy: GuestMessage, at: (i32, i32), client: bool) -> Vec<GuestMessage> {
    if shared.rawinput.pointer.mouse_in_pointer != Some(true) || !client {
        return vec![legacy];
    }
    let (message, kind, change) = match legacy.message {
        0x0200 => (WM_POINTERUPDATE, UPDATE, 0),
        0x0201 | 0x0203 => (WM_POINTERDOWN, DOWN, 1),
        0x0202 => (WM_POINTERUP, UP, 2),
        0x0204 | 0x0206 => (WM_POINTERDOWN, DOWN, 3),
        0x0205 => (WM_POINTERUP, UP, 4),
        0x0207 | 0x0209 => (WM_POINTERDOWN, DOWN, 5),
        0x0208 => (WM_POINTERUP, UP, 6),
        0x020A => (WM_POINTERWHEEL, WHEEL, 0),
        0x020E => (WM_POINTERHWHEEL, HWHEEL, 0),
        _ => return vec![legacy],
    };
    let keys = legacy.wparam & 0xFFFF;
    let mut buttons = 0;
    for (mk, bit) in [(0x1, FIRSTBUTTON), (0x2, SECONDBUTTON), (0x10, THIRDBUTTON)] {
        if keys & mk != 0 {
            buttons |= bit;
        }
    }
    let mut flags = INRANGE | kind | buttons;
    if buttons != 0 {
        flags |= INCONTACT;
    }
    // (Windows' frames: no PRIMARY for a release, nor for a move with a
    // button held; every other mouse frame has it.)
    if kind != UP && !(kind == UPDATE && buttons != 0) {
        flags |= PRIMARY;
    }
    let data = if kind & (WHEEL | HWHEEL) != 0 { (legacy.wparam >> 16) as u16 as i16 as i32 } else { 0 };
    let time = shared.ticks() as u32;
    let state = &mut shared.rawinput.pointer;
    let mut out = Vec::new();
    if state.over != 0 && state.over != legacy.hwnd {
        out.extend(leave(state));
    }
    state.next = state.next.wrapping_add(1);
    let frame = Frame { id: state.next, flags, hwnd: legacy.hwnd, at, time, keys, data, change, legacy: Some(legacy) };
    state.frames.push_back(frame);
    state.last = Some(frame);
    state.over = legacy.hwnd;
    // (wParam: the pointer and its flags' low word; a wheel's has the
    // wheel's turn there instead, as WM_MOUSEWHEEL's: 0x00780001.)
    let high = if data != 0 { u32::from(data as i16 as u16) } else { flags & 0xFFFF };
    out.push(GuestMessage { hwnd: legacy.hwnd, message, wparam: MOUSE_ID | high << 16, lparam: crate::win32::user::make_long(at.0, at.1) });
    out
}

/// WM_POINTERLEAVE to the window the pointer was over (its frame the last
/// one's, as Windows gives it), if any.
fn leave(state: &mut State) -> Option<GuestMessage> {
    let hwnd = core::mem::take(&mut state.over);
    let last = state.last?;
    if hwnd == 0 {
        return None;
    }
    state.frames.push_back(Frame { legacy: None, ..last });
    Some(GuestMessage { hwnd, message: WM_POINTERLEAVE, wparam: MOUSE_ID | (INRANGE | PRIMARY) << 16, lparam: 0 })
}

/// The pointer left every window of the process: WM_POINTERLEAVE to the
/// one it was over.
pub fn left(shared: &mut SharedState) {
    if shared.rawinput.pointer.over == 0 {
        return;
    }
    if let Some(message) = leave(&mut shared.rawinput.pointer) {
        shared.gui.queue.push_back(message);
    }
}

/// `thread` took a pointer message: its frame is the thread's now.
pub fn taken(ctx: &ApiContext, thread: u32, message: &GuestMessage) {
    if !(WM_POINTERUPDATE..=WM_POINTERHWHEEL).contains(&message.message) || message.wparam & 0xFFFF != MOUSE_ID {
        return;
    }
    let mut shared = ctx.shared.borrow_mut();
    let state = &mut shared.rawinput.pointer;
    if let Some(frame) = state.frames.pop_front() {
        state.current.insert(thread, frame);
    }
}

/// DefWindowProc of a mouse's pointer message: the mouse message of its
/// frame, next in the thread's input. None for any other message.
pub fn def_window_proc(ctx: &ApiContext, thread: u32, msg: u32, wparam: u32) -> Option<u32> {
    if !matches!(msg, WM_POINTERUPDATE | WM_POINTERDOWN | WM_POINTERUP | WM_POINTERWHEEL | WM_POINTERHWHEEL) || wparam & 0xFFFF != MOUSE_ID {
        return None;
    }
    let mut shared = ctx.shared.borrow_mut();
    let legacy = shared.rawinput.pointer.current.get_mut(&thread).and_then(|f| f.legacy.take());
    if let Some(legacy) = legacy {
        shared.gui.queue.push_front(legacy);
    }
    Some(0)
}
