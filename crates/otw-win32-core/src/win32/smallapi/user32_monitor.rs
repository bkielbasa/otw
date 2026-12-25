//! USER32's MonitorFromRect and MonitorFromPoint (#2261), as Windows
//! answered `gui2261.c`'s monitors section
//! (testdata/gui2261-monitors-windows.txt) with its one monitor:
//!
//! - flags other than MONITOR_DEFAULTTONULL (0), TOPRIMARY (1) and
//!   TONEAREST (2): NULL, ERROR_INVALID_FLAGS.
//! - A rectangle that shares pixels with the screen, or a point on it, is
//!   on the monitor; one only touching an edge is not. A rectangle with
//!   no width or no height (or turned) counts as the one pixel at its
//!   left top.
//! - Off the screen: NULL for MONITOR_DEFAULTTONULL (the last error
//!   left), the monitor for the two others.
//!
//! OTW has one monitor, the screen. A program that walks from monitor to
//! monitor until there is none (asking with MONITOR_DEFAULTTONULL for a
//! place past the last one's edge) never ended while every place was on
//! it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

use super::{set_error, whole};

/// The one monitor's handle.
const MONITOR: u32 = 0x0001_0001;
const ERROR_INVALID_FLAGS: u32 = 1004;
const MONITOR_DEFAULTTONULL: u32 = 0;
const MONITOR_DEFAULTTONEAREST: u32 = 2;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "MonitorFromRect" => 2,
        // (A POINT by value: two arguments, also of a 64-bit program,
        // whose one is split before it comes here.)
        "MonitorFromPoint" => 3,
        _ => return None,
    })
}

/// Whether the rectangle (left, top, right, bottom) is on a screen of
/// `width` by `height` pixels at the origin.
pub fn on_screen(rect: [i32; 4], width: i32, height: i32) -> bool {
    let [left, top, mut right, mut bottom] = rect;
    if right <= left || bottom <= top {
        (right, bottom) = (left.saturating_add(1), top.saturating_add(1));
    }
    left.max(0) < right.min(width) && top.max(0) < bottom.min(height)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let (rect, flags) = match name {
        "MonitorFromRect" => {
            let bytes = memory.read_bytes_at(whole(ctx, args, 0), 16).unwrap_or_default();
            let word = |i: usize| bytes.get(4 * i..4 * i + 4).map_or(0, |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            ([word(0), word(1), word(2), word(3)], args[1])
        }
        "MonitorFromPoint" => {
            let (x, y) = (args[0] as i32, args[1] as i32);
            ([x, y, x.saturating_add(1), y.saturating_add(1)], args[2])
        }
        _ => return None,
    };
    if flags > MONITOR_DEFAULTTONEAREST {
        set_error(ctx, ERROR_INVALID_FLAGS);
        return Some(0);
    }
    let (width, height) = ctx.shared.borrow().gui.screen;
    let (width, height) = (width as i32, height as i32);
    Some(if flags != MONITOR_DEFAULTTONULL || on_screen(rect, width, height) { MONITOR } else { 0 })
}

#[cfg(test)]
#[path = "user32_monitor_tests.rs"]
mod tests;
