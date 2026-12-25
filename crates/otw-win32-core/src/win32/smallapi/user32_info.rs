//! USER32's InternalGetWindowText and GetWindowInfo (#2229), as Windows
//! answered `conf2229.c` (testdata/conf2229-windows-x64.txt, x86 the
//! same):
//!
//! - InternalGetWindowText(window, buffer, size): the window's own text,
//!   without asking its window procedure (no WM_GETTEXT), cut to
//!   `size - 1` characters and a NUL (a NUL alone for a size of 0 or 1);
//!   the count copied; the last error left. Not a window: 0 and
//!   ERROR_INVALID_WINDOW_HANDLE.
//! - GetWindowInfo(window, info): the window's and the client area's
//!   screen rectangles, its styles, WS_ACTIVECAPTION when active, its
//!   frame's width and height (the client edge not counted: 8 for a
//!   sizing frame, 1 for WS_BORDER), its class's atom and creator version
//!   0x0500; `cbSize` is left as it was, and one that is not 60 still
//!   gets the window's information, with ERROR_INVALID_PARAMETER as the
//!   last error. Not a window: FALSE and ERROR_INVALID_WINDOW_HANDLE.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

use super::{api, release, scratch, set_error};

const U32: &str = "USER32.dll";
const ERROR_INVALID_WINDOW_HANDLE: u32 = 1400;
const ERROR_INVALID_PARAMETER: u32 = 87;
const WINDOWINFO_SIZE: u32 = 60;
const GWL_STYLE: u32 = -16i32 as u32;
const GWL_EXSTYLE: u32 = -20i32 as u32;
const GCW_ATOM: u32 = -32i32 as u32;
const WS_EX_CLIENTEDGE: u32 = 0x200;
const WS_EX_STATICEDGE: u32 = 0x2_0000;
const WS_ACTIVECAPTION: u32 = 1;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetWindowInfo" => 2,
        "InternalGetWindowText" => 3,
        _ => return None,
    })
}

fn rect(memory: &mut dyn GuestMemory, at: u32) -> [i32; 4] {
    let mut r = [0; 4];
    for (i, value) in r.iter_mut().enumerate() {
        *value = memory.read_u32(at + 4 * i as u32).unwrap_or(0) as i32;
    }
    r
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let hwnd = args[0];
    let title = ctx.shared.borrow().gui.window(hwnd).map(|w| w.title.clone());
    Some(match name {
        "InternalGetWindowText" => {
            let Some(title) = title else {
                set_error(ctx, ERROR_INVALID_WINDOW_HANDLE);
                return Some(0);
            };
            let units: Vec<u16> = title.encode_utf16().collect();
            let room = (args[2] as i32).max(1) as usize - 1;
            let kept = units.len().min(room);
            if whole(1) != 0 {
                crate::win32::unicode::write_wide_at(memory, whole(1), &units[..kept], true);
            }
            kept as u32
        }
        "GetWindowInfo" => {
            if title.is_none() {
                set_error(ctx, ERROR_INVALID_WINDOW_HANDLE);
                return Some(0);
            }
            let info = whole(1);
            if memory.read_u32_at(info).unwrap_or(0) != WINDOWINFO_SIZE {
                set_error(ctx, ERROR_INVALID_PARAMETER);
            }
            let buffer = scratch(ctx, memory, 24);
            api(ctx, memory, U32, "GetWindowRect", &[hwnd, buffer]);
            let window = rect(memory, buffer);
            api(ctx, memory, U32, "GetClientRect", &[hwnd, buffer]);
            let size = rect(memory, buffer);
            let _ = memory.write_u32(buffer + 16, 0);
            let _ = memory.write_u32(buffer + 20, 0);
            api(ctx, memory, U32, "ClientToScreen", &[hwnd, buffer + 16]);
            let (x, y) = (memory.read_u32(buffer + 16).unwrap_or(0) as i32, memory.read_u32(buffer + 20).unwrap_or(0) as i32);
            release(ctx, buffer);
            let client = [x, y, x + size[2], y + size[3]];
            let style = api(ctx, memory, U32, "GetWindowLongW", &[hwnd, GWL_STYLE]);
            let ex_style = api(ctx, memory, U32, "GetWindowLongW", &[hwnd, GWL_EXSTYLE]);
            let edge = if ex_style & WS_EX_CLIENTEDGE != 0 { 2 } else if ex_style & WS_EX_STATICEDGE != 0 { 1 } else { 0 };
            let active = api(ctx, memory, U32, "GetActiveWindow", &[]) == hwnd;
            let atom = api(ctx, memory, U32, "GetClassLongW", &[hwnd, GCW_ATOM]) & 0xFFFF;
            let mut bytes = Vec::with_capacity(56);
            for value in window.iter().chain(client.iter()) {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            for value in [
                style,
                ex_style,
                if active { WS_ACTIVECAPTION } else { 0 },
                (client[0] - window[0] - edge).max(0) as u32,
                (window[3] - client[3] - edge).max(0) as u32,
            ] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes.extend_from_slice(&(atom as u16).to_le_bytes());
            bytes.extend_from_slice(&0x0500u16.to_le_bytes());
            let _ = memory.write_bytes_at(info + 4, &bytes);
            1
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "user32_info_tests.rs"]
mod tests;
