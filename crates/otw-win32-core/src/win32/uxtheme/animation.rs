//! Buffered animations (`BeginBufferedAnimation`,
//! `EndBufferedAnimation`, #2831): OTW draws none, so a transition shows
//! its end state at once, as Windows does when it does not animate. As
//! Windows Server 2025 answered `bufanim2831.c` (runs 52580157747 and
//! 52580726017), whatever the style and duration, with client-area
//! animations on or off:
//!
//! * Begin gives a handle, no DC to draw the old state in (NULL) and a
//!   buffered paint's DC for the new one ([`super::buffered`]);
//! * no DC, an empty rectangle, no animation parameters or a wrong
//!   cbSize, or an out not given: NULL, and NULL in the outs given;
//! * `EndBufferedAnimation(h, TRUE)` copies the new state at once, FALSE
//!   nothing; `EndBufferedAnimation(NULL, ...)` is E_INVALIDARG;
//! * `BufferedPaintRenderAnimation` answers FALSE and draws nothing, and
//!   `BufferedPaintStopAllAnimations` is S_OK.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{buffered, read_rect};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// sizeof(BP_ANIMATIONPARAMS): cbSize, dwFlags, style, dwDuration.
const ANIMATION_PARAMS: u32 = 16;

/// BeginBufferedAnimation(hwnd, target, &rect, format, &paint params,
/// &animation params, &from DC, &to DC): the pointers whole (#2085).
pub fn begin(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let (target, format) = (args[1], args[3]);
    let (params, from, to) = (whole(5), whole(6), whole(7));
    let rect = read_rect(memory, whole(2)).filter(|r| r.width() > 0 && r.height() > 0);
    let sized = params != 0 && memory.read_u32_at(params) == Some(ANIMATION_PARAMS);
    let made = match rect {
        Some(rect) if target != 0 && sized && from != 0 && to != 0 => buffered::create(ctx, memory, target, rect, format, true),
        _ => None,
    };
    let (handle, dc) = made.unwrap_or((0, 0));
    if from != 0 {
        let _ = memory.write_ptr_at(from, 0);
    }
    if to != 0 {
        let _ = memory.write_ptr_at(to, u64::from(dc));
    }
    handle
}
