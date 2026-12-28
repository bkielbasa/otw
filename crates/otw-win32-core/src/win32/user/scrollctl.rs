//! The scroll bar functions with SB_CTL: messages to the window (#2392).
//!
//! Windows Server 2025 and 2022, `scripts/windows-oracle/msg2392.c`, run
//! 52407766471 (`testdata/msg2392-windows.txt`): with SB_CTL each function
//! but EnableScrollBar sends the window one message, whatever its class,
//! and answers what its procedure does. A program's own scroll bar class
//! answers them; a window that leaves them to DefWindowProc has position
//! 0, and the outs stay as they were.
//!
//! | Function | Message | Answer |
//! | --- | --- | --- |
//! | SetScrollRange | SBM_SETSCROLLINFO, SIF_RANGE | TRUE |
//! | SetScrollPos | SBM_SETSCROLLINFO, SIF_POS and 0x1000 | the procedure's |
//! | SetScrollInfo | SBM_SETSCROLLINFO, the caller's SCROLLINFO | the procedure's |
//! | GetScrollInfo | SBM_GETSCROLLINFO, the caller's SCROLLINFO | TRUE |
//! | GetScrollPos | SBM_GETPOS | the procedure's |
//! | GetScrollRange | SBM_GETRANGE, the caller's two pointers | TRUE |
//!
//! OTW answered from what it kept of the window itself, so a program whose
//! control handles these messages was never asked.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub const SBM_GETPOS: u32 = 0x00E1;
pub const SBM_GETRANGE: u32 = 0x00E3;
pub const SBM_SETSCROLLINFO: u32 = 0x00E9;
pub const SBM_GETSCROLLINFO: u32 = 0x00EA;

const SCROLLINFO_SIZE: u32 = 28;
const SIF_RANGE: u32 = 0x1;
const SIF_POS: u32 = 0x4;
/// The bit no header names in SetScrollPos' SCROLLINFO: the procedure
/// answers the position before, not the one after.
pub const SIF_ANSWER_PREVIOUS: u32 = 0x1000;
const ERROR_INVALID_WINDOW_HANDLE: u32 = 1400;

/// The function's answer; None: not one of those that send a message.
/// `whole` are its arguments, the pointers above 4 GiB too.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], whole: &[u64]) -> Option<u32> {
    if !matches!(name, "SetScrollRange" | "SetScrollPos" | "SetScrollInfo" | "GetScrollInfo" | "GetScrollPos" | "GetScrollRange") {
        return None;
    }
    let hwnd = args[0];
    if !is_window(ctx, hwnd) {
        if window_owner(ctx, hwnd).0 == 0 {
            ctx.shared.borrow_mut().last_error = ERROR_INVALID_WINDOW_HANDLE;
        }
        return Some(0);
    }
    Some(match name {
        "SetScrollRange" => {
            set(ctx, memory, hwnd, SIF_RANGE, (args[2], args[3]), 0, args[4] != 0);
            1
        }
        "SetScrollPos" => set(ctx, memory, hwnd, SIF_POS | SIF_ANSWER_PREVIOUS, (0, 0), args[2], args[3] != 0),
        "SetScrollInfo" => send_whole(ctx, memory, hwnd, SBM_SETSCROLLINFO, u64::from(args[3] != 0), whole[2]),
        "GetScrollInfo" => {
            send_whole(ctx, memory, hwnd, SBM_GETSCROLLINFO, 0, whole[2]);
            1
        }
        "GetScrollPos" => send(ctx, memory, hwnd, SBM_GETPOS, 0, 0),
        _ => {
            send_whole(ctx, memory, hwnd, SBM_GETRANGE, whole[2], whole[3]);
            1
        }
    })
}

/// SBM_SETSCROLLINFO with a SCROLLINFO of the system's.
fn set(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, mask: u32, range: (u32, u32), position: u32, redraw: bool) -> u32 {
    let info = scratch(ctx, SCROLLINFO_SIZE);
    if info == 0 {
        return 0;
    }
    let fields = [SCROLLINFO_SIZE, mask, range.0, range.1, 0, position, 0];
    let _ = memory.write_bytes(info, &fields.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
    let answer = send(ctx, memory, hwnd, SBM_SETSCROLLINFO, u32::from(redraw), info);
    free_scratch(ctx, info);
    answer
}

/// A message whose parameters are the caller's pointers, whole.
fn send_whole(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u64, lparam: u64) -> u32 {
    crate::win32::x64::as_call(ctx, &[u64::from(msg), wparam, lparam], || send(ctx, memory, hwnd, msg, wparam as u32, lparam as u32))
}
