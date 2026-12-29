//! Touch input and gestures on a machine without a digitizer (#1612):
//! no WM_TOUCH or WM_GESTURE ever comes, so no handle names any; the
//! gesture configuration a program sets is kept and given back. As
//! Windows Server 2025 and 2022 answered `raw1612.c` (no touch device,
//! GetSystemMetrics(SM_DIGITIZER) and SM_MAXIMUMTOUCHES 0; runs
//! 51596183513 and, for the gesture configuration, 51596692433).
//! RegisterTouchWindow and its kin are `nt6::display`'s.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

#[cfg(test)]
#[path = "gesture_tests.rs"]
mod tests;

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_NO_DATA: u32 = 232;
const ERROR_INVALID_FLAGS: u32 = 1004;
const ERROR_INVALID_WINDOW_HANDLE: u32 = 1400;

/// GID_ZOOM ... GID_PRESSANDTAP.
const FIRST_GESTURE: u32 = 3;
const LAST_GESTURE: u32 = 7;
/// GetGestureConfig's GCF_INCLUDE_ANCESTORS.
const GCF_INCLUDE_ANCESTORS: u32 = 1;

/// The flags a gesture may want or block (GC_PAN's five for GID_PAN,
/// one for each of the others; GID_ALL's GC_ALLGESTURES).
fn valid_bits(id: u32) -> Option<u32> {
    match id {
        0 | 3 | 5 | 6 | 7 => Some(1),
        4 => Some(0x1F),
        _ => None,
    }
}

/// Each window's gestures set (SetGestureConfig): (want, block) by id.
#[derive(Debug, Default)]
pub struct State {
    config: HashMap<(u32, u32), (u32, u32)>,
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CloseTouchInputHandle" | "CloseGestureInfoHandle" => 1,
        "GetGestureInfo" => 2,
        "GetGestureExtraArgs" => 3,
        "GetTouchInputInfo" => 4,
        "SetGestureConfig" => 5,
        "GetGestureConfig" => 6,
        _ => return None,
    })
}

fn fail(ctx: &ApiContext, code: u32) -> u32 {
    ctx.shared.borrow_mut().last_error = code;
    0
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], count: usize) -> Option<ApiOutcome> {
    let a = |i: usize| args.get(i).copied().unwrap_or(0);
    // (Pointers whole: a 64-bit program's may be above 4 GiB, #2246.)
    let at = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let x64 = memory.ptr_size() == 8;
    let value = match name {
        // (input, count, inputs, size): a TOUCHINPUT's size checked first.
        "GetTouchInputInfo" => fail(ctx, if a(3) != if x64 { 48 } else { 40 } { ERROR_INVALID_PARAMETER } else { ERROR_INVALID_HANDLE }),
        // (info): GESTUREINFO's cbSize checked first.
        "GetGestureInfo" => {
            let size = if at(1) == 0 { 0 } else { memory.read_u32_at(at(1)).unwrap_or(0) };
            fail(ctx, if size != if x64 { 56 } else { 48 } { ERROR_INVALID_PARAMETER } else { ERROR_INVALID_HANDLE })
        }
        "GetGestureExtraArgs" => fail(ctx, ERROR_NO_DATA),
        // A NULL handle: FALSE with the error as it was.
        "CloseTouchInputHandle" | "CloseGestureInfoHandle" if a(0) == 0 => 0,
        "CloseTouchInputHandle" | "CloseGestureInfoHandle" => fail(ctx, ERROR_INVALID_HANDLE),
        "SetGestureConfig" => set_config(ctx, memory, a(0), a(1), a(2), at(3), a(4)),
        "GetGestureConfig" => get_config(ctx, memory, a(0), a(2), at(3), at(4), a(5)),
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

/// SetGestureConfig(window, reserved, count, configs, size): every
/// GESTURECONFIG (dwID, dwWant, dwBlock) checked (an id of GID_ALL 0 or
/// GID_ZOOM ... GID_PRESSANDTAP, only that gesture's flags), then all
/// kept; GID_ALL with GC_ALLGESTURES wants every flag of each.
fn set_config(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, reserved: u32, count: u32, at: u64, size: u32) -> u32 {
    if !crate::win32::user::is_window(ctx, hwnd) {
        return fail(ctx, ERROR_INVALID_WINDOW_HANDLE);
    }
    if reserved != 0 || count == 0 || size != 12 || at == 0 {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    let mut configs = Vec::new();
    for i in 0..count.min(64) {
        let field = |memory: &mut dyn GuestMemory, f: u32| memory.read_u32_at(at + u64::from(i * 12 + f * 4)).unwrap_or(0);
        let (id, want, block) = (field(memory, 0), field(memory, 1), field(memory, 2));
        match valid_bits(id) {
            Some(bits) if (want | block) & !bits == 0 => configs.push((id, want, block)),
            _ => return fail(ctx, ERROR_INVALID_PARAMETER),
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    let state = &mut shared.rawinput.gestures;
    for (id, want, block) in configs {
        if id == 0 {
            for id in FIRST_GESTURE..=LAST_GESTURE {
                let all = valid_bits(id).unwrap_or(0);
                let value = if want & 1 != 0 { (all, 0) } else { (0, if block & 1 != 0 { all } else { 0 }) };
                state.config.insert((hwnd, id), value);
            }
        } else {
            state.config.insert((hwnd, id), (want, block));
        }
    }
    1
}

/// GetGestureConfig(window, reserved, flags, &count, configs, size): for
/// each GESTURECONFIG's dwID (GID_ZOOM ... GID_PRESSANDTAP only) what the
/// window set, else nothing wanted or blocked (0, 0: Windows' answer for
/// a window that set none); with GCF_INCLUDE_ANCESTORS what the nearest
/// parent that set it did.
fn get_config(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, flags: u32, count_at: u64, at: u64, size: u32) -> u32 {
    if !crate::win32::user::is_window(ctx, hwnd) {
        return fail(ctx, ERROR_INVALID_WINDOW_HANDLE);
    }
    if flags & !GCF_INCLUDE_ANCESTORS != 0 {
        return fail(ctx, ERROR_INVALID_FLAGS);
    }
    let count = if count_at == 0 { 0 } else { memory.read_u32_at(count_at).unwrap_or(0) };
    if size != 12 || count == 0 || at == 0 {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    let ids: Vec<u32> = (0..count.min(64)).map(|i| memory.read_u32_at(at + u64::from(i * 12)).unwrap_or(0)).collect();
    if ids.iter().any(|id| !(FIRST_GESTURE..=LAST_GESTURE).contains(id)) {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    let answers: Vec<(u32, u32)> = {
        let shared = ctx.shared.borrow();
        let state = &shared.rawinput.gestures;
        ids.iter()
            .map(|&id| {
                let mut window = hwnd;
                loop {
                    if let Some(&value) = state.config.get(&(window, id)) {
                        return value;
                    }
                    let parent = shared.gui.window(window).filter(|w| w.style & 0x4000_0000 != 0).map(|w| w.parent).unwrap_or(0);
                    if flags & GCF_INCLUDE_ANCESTORS == 0 || parent == 0 {
                        return (0, 0);
                    }
                    window = parent;
                }
            })
            .collect()
    };
    for (i, (want, block)) in answers.into_iter().enumerate() {
        let va = at + i as u64 * 12;
        let _ = memory.write_u32_at(va + 4, want);
        let _ = memory.write_u32_at(va + 8, block);
    }
    1
}
