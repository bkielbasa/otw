//! Direct2D's window render targets (ID2D1HwndRenderTarget), as
//! Scintilla in Notepad4 draws its text area with one (#2909). OTW keeps
//! such a target's pixels itself (BGRA, the alpha ignored), and EndDraw
//! puts them into the window's client area with GDI.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;

fn api(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

/// The most pixels a target of OTW's own may have.
const MOST_PIXELS: u64 = 1 << 24;

/// A buffer of `width` by `height` pixels of `bytes_each` for target
/// `va`, all zero.
pub(super) fn new_buffer(ctx: &ApiContext, va: u32, width: u32, height: u32, bytes_each: usize) {
    let bytes = vec![0; width as usize * height as usize * bytes_each];
    ctx.shared.borrow_mut().ext.get_mut::<State>().buffers.insert(va, bytes);
}

pub(super) fn fits(width: u32, height: u32) -> bool {
    u64::from(width) * u64::from(height) <= MOST_PIXELS
}

/// CreateHwndRenderTarget(&properties, &window properties, &target).
pub(super) fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, factory: u32, props: u64, window: u64, out: u64) -> u64 {
    if out != 0 {
        write_ptr(memory, out, 0);
    }
    if props == 0 || window == 0 || out == 0 {
        return E_INVALIDARG;
    }
    // D2D1_HWND_RENDER_TARGET_PROPERTIES: the window, the size in pixels
    // (taken as given: none is 0 by 0, as Windows reports), the present
    // options.
    let size = u64::from(memory.ptr_size());
    let hwnd = read_ptr(memory, window) as u32;
    let (width, height) = (read32(memory, window + size), read32(memory, window + size + 4));
    if hwnd == 0 || !fits(width, height) {
        return E_INVALIDARG;
    }
    let dpi = floats::<2>(memory, props + 12).unwrap_or([0.0; 2]);
    let dpi = if dpi[0] > 0.0 && dpi[1] > 0.0 { (dpi[0], dpi[1]) } else { (96.0, 96.0) };
    add_ref(ctx, factory);
    let target = Target { dpi, ..Target::new(factory, Backing::Window(hwnd), width, height, BGRA, IGNORE) };
    let made = new_object(ctx, memory, Object::Target(target));
    new_buffer(ctx, made, width, height, 4);
    write_ptr(memory, out, u64::from(made));
    S_OK
}

/// What ID2D1HwndRenderTarget adds to ID2D1RenderTarget's methods.
pub(super) fn method(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, mut target: Target, method: &str, a: &[u64]) -> Option<u64> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let Backing::Window(hwnd) = target.backing else { return None };
    Some(match method {
        // D2D1_WINDOW_STATE_NONE.
        "CheckWindowState" => 0,
        "Resize" => {
            // (&size in pixels)
            let (width, height) = (read32(memory, arg(1)), read32(memory, arg(1) + 4));
            if arg(1) == 0 || !fits(width, height) {
                return Some(E_INVALIDARG);
            }
            if (width, height) != (target.width, target.height) {
                (target.width, target.height) = (width, height);
                new_buffer(ctx, this as u32, width, height, 4);
                set_object(ctx, this, Object::Target(target));
            }
            S_OK
        }
        "GetHwnd" => u64::from(hwnd),
        _ => return None,
    })
}

/// A window target's pixels put into its window's client area.
pub(super) fn present(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, target: &Target) {
    let Backing::Window(hwnd) = target.backing else { return };
    let (width, height) = (target.width, target.height);
    if width == 0 || height == 0 {
        return;
    }
    let length = width as usize * height as usize * 4;
    let Some(block) = ctx.shared.borrow_mut().heap.alloc(length as u32 + 40) else { return };
    let mut info = [0u8; 40];
    info[0..4].copy_from_slice(&40u32.to_le_bytes());
    info[4..8].copy_from_slice(&(width as i32).to_le_bytes());
    info[8..12].copy_from_slice(&(-(height as i32)).to_le_bytes());
    info[12..14].copy_from_slice(&1u16.to_le_bytes());
    info[14..16].copy_from_slice(&32u16.to_le_bytes());
    let _ = memory.write_bytes(block, &info);
    let written = ctx.shared.borrow().ext.get::<State>().buffers.get(&(this as u32)).is_some_and(|pixels| memory.write_bytes(block + 40, pixels).is_some());
    let dc = if written { api(ctx, memory, "USER32.dll", "GetDC", &[hwnd]) } else { 0 };
    if dc != 0 {
        api(ctx, memory, "GDI32.dll", "SetDIBitsToDevice", &[dc, 0, 0, width, height, 0, 0, 0, height, block + 40, block, 0]);
        api(ctx, memory, "USER32.dll", "ReleaseDC", &[hwnd, dc]);
    }
    ctx.shared.borrow_mut().heap.free(block);
}
