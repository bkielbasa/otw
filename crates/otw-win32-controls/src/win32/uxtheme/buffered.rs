//! Buffered painting (`BeginBufferedPaint` .. `EndBufferedPaint`, #488):
//! an off-screen bitmap the size of the target rectangle, in a memory DC
//! whose window origin is the rectangle's top-left, copied whole onto the
//! target when the paint ends. As Windows does it (the theme488b probe,
//! run 50533952270, Server 2022 and 2025):
//!
//! * the buffer starts all zero, alpha included (a 1-bit one's 0 is
//!   white), and
//!   BPPF_ERASE changes nothing;
//! * the memory DC has the target's font and brush, not its text colour;
//! * `EndBufferedPaint(h, TRUE)` copies the whole rectangle, undrawn
//!   pixels too, clipped by the target's clipping only (BPPF_NOCLIP and
//!   an exclude rectangle make no difference); FALSE copies nothing;
//! * BPBF_COMPATIBLEBITMAP's bits are not given (E_FAIL); a DIB's rows
//!   are the rectangle's width, a 1-bit one's rounded up to 32 pixels;
//! * an empty rectangle or no DC: no buffer, and no error;
//!   `EndBufferedPaint(NULL)` is E_INVALIDARG.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{call, read_rect, E_FAIL, E_INVALIDARG, S_OK};
use crate::win32::gdi;
use crate::win32::gfx::Rect;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// BP_BUFFERFORMAT.
const BPBF_COMPATIBLEBITMAP: u32 = 0;
const BPBF_TOPDOWNDIB: u32 = 2;
const BPBF_TOPDOWNMONODIB: u32 = 3;
/// The first buffered paint handle.
const HANDLE_BASE: u32 = 0x7A71_0001;

/// One buffered paint under way.
#[derive(Clone, Debug, Default)]
pub struct Buffer {
    pub target: u32,
    pub rect: Rect,
    pub dc: u32,
    bitmap: u32,
    old_bitmap: u32,
    /// The DIB section's bits, its row in pixels and bits per pixel.
    bits: u32,
    row: i32,
    bpp: u32,
    format: u32,
    /// An animation's ([`super::animation`]): ended by
    /// `EndBufferedAnimation`, not `EndBufferedPaint`.
    animation: bool,
}

impl Buffer {
    /// The guest address of pixel (x, y) of the buffer (buffer
    /// coordinates) in a 32-bit buffer, top-down or bottom-up.
    fn pixel_va(&self, x: i32, y: i32) -> u32 {
        let height = self.rect.height();
        let line = if self.format == BPBF_TOPDOWNDIB || self.format == BPBF_TOPDOWNMONODIB { y } else { height - 1 - y };
        self.bits + ((line * self.row + x) * 4) as u32
    }
}

/// BeginBufferedPaint(target, &rect, format, &params, &dc): the rectangle
/// and the DC's out whole (#2085).
pub fn begin(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let (target, format, out) = (args[0], args[2], whole(4));
    let rect = read_rect(memory, whole(1)).filter(|r| r.width() > 0 && r.height() > 0);
    let (Some(rect), true) = (rect, target != 0) else {
        if out != 0 {
            let _ = memory.write_ptr_at(out, 0);
        }
        return 0;
    };
    let Some((handle, dc)) = create(ctx, memory, target, rect, format, false) else { return 0 };
    if out != 0 {
        let _ = memory.write_ptr_at(out, u64::from(dc));
    }
    handle
}

/// A buffer for `rect` of `target`, under way: its handle and DC.
pub(super) fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u32, rect: Rect, format: u32, animation: bool) -> Option<(u32, u32)> {
    let mono = format == BPBF_TOPDOWNMONODIB;
    let (width, height) = (rect.width(), rect.height());
    let row = if mono { (width + 31) / 32 * 32 } else { width };
    let bpp = if mono { 1 } else { 32 };
    let dc = call(ctx, memory, "GDI32.dll", "CreateCompatibleDC", &[target]);
    if dc == 0 {
        return None;
    }
    // BITMAPINFO: the header, then black and white for a 1-bit one; the
    // bits' address after it.
    let info = crate::win32::user::scratch(ctx, 64);
    let mut header = Vec::with_capacity(56);
    let top_down = format == BPBF_TOPDOWNDIB || mono;
    for value in [40, row, if top_down { -height } else { height }] {
        header.extend_from_slice(&(value as i32).to_le_bytes());
    }
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&(bpp as u16).to_le_bytes());
    header.extend_from_slice(&[0; 24]);
    // (A 1-bit buffer's 0 is white, 1 black: it starts white, and what
    // is drawn dark in it is set.)
    header.extend_from_slice(&0x00FF_FFFFu32.to_le_bytes());
    header.extend_from_slice(&0u32.to_le_bytes());
    let _ = memory.write_bytes(info, &header);
    let bits_at = info + 56;
    let _ = memory.write_ptr(bits_at, 0);
    let bitmap = call(ctx, memory, "GDI32.dll", "CreateDIBSection", &[dc, info, 0, bits_at, 0, 0]);
    let bits = memory.read_u32(bits_at).unwrap_or(0);
    crate::win32::user::free_scratch(ctx, info);
    if bitmap == 0 {
        call(ctx, memory, "GDI32.dll", "DeleteDC", &[dc]);
        return None;
    }
    let old_bitmap = call(ctx, memory, "GDI32.dll", "SelectObject", &[dc, bitmap]);
    call(ctx, memory, "GDI32.dll", "SetWindowOrgEx", &[dc, rect.left as u32, rect.top as u32, 0]);
    // The target's font and brush (OBJ_FONT, OBJ_BRUSH).
    for kind in [6, 2] {
        let object = call(ctx, memory, "GDI32.dll", "GetCurrentObject", &[target, kind]);
        if object != 0 {
            call(ctx, memory, "GDI32.dll", "SelectObject", &[dc, object]);
        }
    }
    let buffer = Buffer { target, rect, dc, bitmap, old_bitmap, bits, row, bpp, format, animation };
    let mut shared = ctx.shared.borrow_mut();
    let ext = shared.ext.get_mut::<super::UxThemeExt>();
    let handle = (HANDLE_BASE..).find(|h| !ext.buffered.contains_key(h)).unwrap_or(HANDLE_BASE);
    ext.buffered.insert(handle, buffer);
    Some((handle, dc))
}

fn buffer(ctx: &ApiContext, handle: u32) -> Option<Buffer> {
    ctx.shared.borrow().ext.find::<super::UxThemeExt>()?.buffered.get(&handle).cloned()
}

/// EndBufferedPaint and, with `animation`, EndBufferedAnimation.
pub fn end(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, update: bool, animation: bool) -> u32 {
    if buffer(ctx, handle).is_none_or(|b| b.animation != animation) {
        return E_INVALIDARG;
    }
    let Some(b) = ctx.shared.borrow_mut().ext.get_mut::<super::UxThemeExt>().buffered.remove(&handle) else { return E_INVALIDARG };
    if update {
        let r = b.rect;
        // SRCCOPY, the whole rectangle: the target's clipping is all
        // that holds it back.
        call(ctx, memory, "GDI32.dll", "BitBlt", &[b.target, r.left as u32, r.top as u32, r.width() as u32, r.height() as u32, b.dc, r.left as u32, r.top as u32, 0x00CC_0020]);
    }
    call(ctx, memory, "GDI32.dll", "SelectObject", &[b.dc, b.old_bitmap]);
    call(ctx, memory, "GDI32.dll", "DeleteObject", &[b.bitmap]);
    call(ctx, memory, "GDI32.dll", "DeleteDC", &[b.dc]);
    S_OK
}

/// GetBufferedPaintDC, GetBufferedPaintTargetDC.
pub fn dc(ctx: &ApiContext, handle: u32, target: bool) -> u32 {
    buffer(ctx, handle).map_or(0, |b| if target { b.target } else { b.dc })
}

pub fn target_rect(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, out: u64) -> u32 {
    let Some(b) = buffer(ctx, handle) else { return E_INVALIDARG };
    if gdi::write_rect_at(memory, out, b.rect).is_none() {
        return E_INVALIDARG;
    }
    S_OK
}

/// GetBufferedPaintBits(handle, &bits, &row).
pub fn bits(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, out: u64, row: u64) -> u32 {
    let Some(b) = buffer(ctx, handle) else { return E_INVALIDARG };
    if b.format == BPBF_COMPATIBLEBITMAP {
        return E_FAIL;
    }
    if out != 0 {
        let _ = memory.write_ptr_at(out, u64::from(b.bits));
    }
    if row != 0 {
        let _ = memory.write_u32_at(row, b.row as u32);
    }
    S_OK
}

/// The part of the buffer `rect` (target coordinates; none: all) covers,
/// in buffer coordinates.
fn area(memory: &mut dyn GuestMemory, b: &Buffer, rect: u64) -> Rect {
    let whole = Rect::new(0, 0, b.rect.width(), b.rect.height());
    match read_rect(memory, rect).filter(|_| rect != 0) {
        Some(r) => whole.intersect(&Rect::new(r.left - b.rect.left, r.top - b.rect.top, r.right - b.rect.left, r.bottom - b.rect.top)),
        None => whole,
    }
}

/// BufferedPaintClear(handle, rect): zero, alpha too; BufferedPaintSetAlpha
/// (handle, rect, alpha): the alpha byte of each pixel. In the bits, as
/// the buffer is a DIB section.
pub fn set_pixels(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, rect: u64, alpha: Option<u8>) -> u32 {
    let Some(b) = buffer(ctx, handle) else { return E_INVALIDARG };
    let r = area(memory, &b, rect);
    if b.bpp != 32 {
        // (A 1-bit buffer has no alpha; cleared, its bytes are zero:
        // white.)
        if alpha.is_none() && r.width() > 0 {
            let stride = (b.row / 8) as u32;
            let (first, last) = ((r.left / 8) as u32, ((r.right + 7) / 8) as u32);
            for y in r.top..r.bottom {
                let _ = memory.write_bytes(b.bits + y as u32 * stride + first, &vec![0; (last - first) as usize]);
            }
        }
        return S_OK;
    }
    for y in r.top..r.bottom {
        for x in r.left..r.right {
            let va = b.pixel_va(x, y);
            match alpha {
                None => {
                    let _ = memory.write_u32(va, 0);
                }
                Some(alpha) => {
                    let _ = memory.write_bytes(va + 3, &[alpha]);
                }
            }
        }
    }
    S_OK
}
