//! SetWindowCompositionAttribute (#2911): undocumented, and what programs
//! with a dark mode of their own say their title bar is dark with
//! (Notepad3, Notepad++), as with DwmSetWindowAttribute's
//! DWMWA_USE_IMMERSIVE_DARK_MODE.
//!
//! As Windows Server 2025 and 2022 answered `start2911.c`
//! (testdata/start2911-wca-windows.txt), 32- and 64-bit alike:
//!
//! - The dark mode colours (26): four bytes and more, not 0 is dark, and
//!   DwmGetWindowAttribute then says so. Less is ERROR_INSUFFICIENT_BUFFER,
//!   no value ERROR_NOACCESS, any but a top-level window of the program's
//!   ERROR_INVALID_HANDLE. No structure is ERROR_NOACCESS.
//! - Of the other attributes some can be set and some can not, by number,
//!   an accent (19) of 16 bytes among those that can. OTW answers as
//!   Windows and changes nothing for them: the window is drawn as it was,
//!   as with DwmEnableBlurBehindWindow. Above 26 is Server 2022's answer.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::GuestMemoryAt;

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_NOACCESS: u32 = 998;
const DARK_MODE_COLOURS: u32 = 26;

pub fn arg_count(name: &str) -> Option<usize> {
    (name == "SetWindowCompositionAttribute").then_some(2)
}

/// What an attribute but the dark mode colours answers for a value of
/// `size` bytes: Ok, or the error.
fn other(attribute: u32, size: u64) -> Result<(), u32> {
    match attribute {
        5 | 8 | 19 | 22 if size < 16 => Err(ERROR_INSUFFICIENT_BUFFER),
        12 => Err(ERROR_INSUFFICIENT_BUFFER),
        23 => Err(ERROR_ACCESS_DENIED),
        0 | 1 | 5 | 8 | 14 | 18 | 21 => Err(ERROR_INVALID_PARAMETER),
        ..=25 if size < 4 => Err(ERROR_INSUFFICIENT_BUFFER),
        ..=25 => Ok(()),
        _ => Err(ERROR_INVALID_PARAMETER),
    }
}

/// (window, &{attribute, value, its size})
fn set(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, data: u64) -> Result<(), u32> {
    let pointer = u64::from(memory.ptr_size());
    let attribute = if data == 0 { None } else { memory.read_u32_at(data) }.ok_or(ERROR_NOACCESS)?;
    let value = memory.read_ptr_at(data + pointer).ok_or(ERROR_NOACCESS)?;
    let size = memory.read_ptr_at(data + 2 * pointer).ok_or(ERROR_NOACCESS)?;
    if attribute != DARK_MODE_COLOURS {
        other(attribute, size)?;
    } else if size < 4 {
        return Err(ERROR_INSUFFICIENT_BUFFER);
    }
    let first = if value == 0 { None } else { memory.read_u32_at(value) }.ok_or(ERROR_NOACCESS)?;
    if super::affinity::own_top_level(ctx, hwnd) != Some(true) {
        return Err(ERROR_INVALID_HANDLE);
    }
    if attribute == DARK_MODE_COLOURS {
        if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            window.dwm_dark_frame = first != 0;
        }
    }
    Ok(())
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let data = crate::win32::x64::whole_arg(ctx, args, 1);
    match set(ctx, memory, args[0], data) {
        Ok(()) => 1,
        Err(error) => {
            ctx.shared.borrow_mut().last_error = error;
            0
        }
    }
}
