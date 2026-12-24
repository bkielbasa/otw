//! IDWriteBitmapRenderTarget to IDWriteBitmapRenderTarget2 (#1980): a
//! memory DC holding a 32-bit DIB that glyph runs are drawn into, as
//! IDWriteGdiInterop::CreateBitmapRenderTarget makes it. Sublime Text 4
//! draws all of its text so, then blits the DC to its window.
//!
//! What Windows does, measured by `bmp1980.cpp` (`testdata/bmp1980-windows.txt`):
//! the DC is a new memory DC (whatever DC the program passed) in
//! GM_ADVANCED, otherwise at its defaults; the DIB is BI_RGB, 32 bits,
//! top-down, all zero, and a target of no pixels (a width or height of
//! 0) has none: the DC keeps its 1x1 monochrome bitmap. Resize keeps the
//! DC and the pixels at the top left (a new DIB, the old one deleted), is
//! nothing at the same size, and fails with E_FAIL, changing nothing, for
//! a DIB that cannot be made. DrawGlyphRun blends the run's coverage in
//! the text colour into the pixels: with ClearType antialiasing (the
//! default) the colour channels only, the alpha bytes as they were; with
//! grayscale antialiasing the alpha too, as if the colour were opaque.
//! Its black box is the pixels the run's ink covers, not clipped to the
//! bitmap; an empty one (a space, no glyphs) is the origin's pixel. No
//! rendering parameters, or a run without a face, is E_INVALIDARG with
//! the box emptied; a target of no pixels draws nothing and leaves it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;

/// What a bitmap render target holds.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Target {
    /// Its memory DC.
    pub(super) dc: u32,
    /// Its DIB section and the DIB's bits (none for a target of no
    /// pixels), and the bitmap the DC had first, selected back then.
    pub(super) dib: Option<(u32, u32)>,
    pub(super) first: u32,
    /// GetSize's: what was asked for, whatever a DIB was made of it.
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) pixels_per_dip: f32,
    pub(super) transform: [f32; 6],
    /// DWRITE_TEXT_ANTIALIAS_MODE: 0 ClearType, 1 grayscale.
    pub(super) antialias: u32,
}

fn gdi(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

/// A top-down 32-bit DIB section of `width` by `height`, all zero, made
/// for `dc`: (bitmap, bits), or None if GDI could not make it.
fn new_dib(ctx: &ApiContext, memory: &mut dyn GuestMemory, dc: u32, width: u32, height: u32) -> Option<(u32, u32)> {
    let (w, h) = (i32::try_from(width).ok()?, i32::try_from(height).ok()?);
    if !crate::win32::gfx::surface_fits(w, h) {
        return None;
    }
    let block = ctx.shared.borrow_mut().heap.alloc(48)?;
    let mut info = [0u8; 48];
    info[0..4].copy_from_slice(&40u32.to_le_bytes());
    info[4..8].copy_from_slice(&w.to_le_bytes());
    info[8..12].copy_from_slice(&(-h).to_le_bytes());
    info[12..14].copy_from_slice(&1u16.to_le_bytes());
    info[14..16].copy_from_slice(&32u16.to_le_bytes());
    let _ = memory.write_bytes(block, &info);
    let bitmap = gdi(ctx, memory, "CreateDIBSection", &[dc, block, 0, block + 40, 0, 0]);
    let bits = read_ptr(memory, u64::from(block + 40)) as u32;
    ctx.shared.borrow_mut().heap.free(block);
    if bitmap == 0 || bits == 0 {
        if bitmap != 0 {
            gdi(ctx, memory, "DeleteObject", &[bitmap]);
        }
        return None;
    }
    memory.fill_bytes_at(u64::from(bits), 0, width as usize * height as usize * 4)?;
    Some((bitmap, bits))
}

/// CreateBitmapRenderTarget(hdc, width, height, &target): its HRESULT.
pub(super) fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let (width, height, out) = (arg(2) as u32, arg(3) as u32, arg(4));
    put_ptr(memory, out, 0);
    let dc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    if dc == 0 {
        return E_FAIL;
    }
    gdi(ctx, memory, "SetGraphicsMode", &[dc, 2]);
    let mut target = Target { dc, dib: None, first: 0, width, height, pixels_per_dip: 1.0, transform: IDENTITY, antialias: 0 };
    if width != 0 && height != 0 {
        let Some(dib) = new_dib(ctx, memory, dc, width, height) else {
            gdi(ctx, memory, "DeleteDC", &[dc]);
            return E_FAIL;
        };
        target.first = gdi(ctx, memory, "SelectObject", &[dc, dib.0]);
        target.dib = Some(dib);
    }
    let object = new_object(ctx, memory, SYSTEM, Object::BitmapTarget);
    ctx.shared.borrow_mut().ext.get_mut::<State>().targets.insert(object, target);
    put_ptr(memory, out, object);
    S_OK
}

/// Release's end of a target: its DC, its DIB and its memory.
pub(super) fn released(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32) {
    let target = {
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<State>();
        state.objects.remove(&this);
        state.targets.remove(&this)
    };
    if let Some(target) = target {
        gdi(ctx, memory, "DeleteDC", &[target.dc]);
        if let Some((bitmap, _)) = target.dib {
            gdi(ctx, memory, "DeleteObject", &[bitmap]);
        }
    }
    ctx.shared.borrow_mut().heap.free(this);
}

fn target_of(ctx: &ApiContext, this: u32) -> Option<Target> {
    ctx.shared.borrow().ext.get::<State>().targets.get(&this).cloned()
}

fn keep(ctx: &ApiContext, this: u32, target: Target) {
    ctx.shared.borrow_mut().ext.get_mut::<State>().targets.insert(this, target);
}

fn put_rect(memory: &mut dyn GuestMemory, at: u64, rect: [i32; 4]) {
    if at != 0 {
        let bytes: Vec<u8> = rect.iter().flat_map(|v| v.to_le_bytes()).collect();
        let _ = memory.write_bytes_at(at, &bytes);
    }
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, a: &[u64]) -> text::Answer {
    use text::Answer::{Float, Value};
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let this = arg(0) as u32;
    let Some(mut target) = target_of(ctx, this) else { return Value(E_INVALIDARG) };
    match method {
        "DrawGlyphRun" => {
            // (FLOAT x, FLOAT y, measuring mode, run, params, colour, &box)
            let origin = (text::float_at(memory, a, 1, 0), text::float_at(memory, a, 2, 1));
            let at = |i: usize| arg(int_at(memory, i, 2));
            let (run, params, colour, rect) = (at(4), at(5), at(6) as u32, at(7));
            Value(draw_glyph_run(ctx, memory, &target, origin, run, params, colour, rect))
        }
        "GetMemoryDC" => Value(u64::from(target.dc)),
        "GetPixelsPerDip" => Float(target.pixels_per_dip),
        "SetPixelsPerDip" => {
            let value = text::float_at(memory, a, 1, 0);
            if !(value > 0.0 && value.is_finite()) {
                return Value(E_INVALIDARG);
            }
            target.pixels_per_dip = value;
            keep(ctx, this, target);
            Value(S_OK)
        }
        "GetCurrentTransform" => {
            if arg(1) == 0 {
                return Value(E_INVALIDARG);
            }
            let bytes: Vec<u8> = target.transform.iter().flat_map(|v| v.to_le_bytes()).collect();
            let _ = memory.write_bytes_at(arg(1), &bytes);
            Value(S_OK)
        }
        "SetCurrentTransform" => {
            // NULL is the identity; any other matrix is kept as it is.
            target.transform = if arg(1) == 0 {
                IDENTITY
            } else {
                let Some(bytes) = memory.read_bytes_at(arg(1), 24) else { return Value(E_INVALIDARG) };
                std::array::from_fn(|i| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4])))
            };
            keep(ctx, this, target);
            Value(S_OK)
        }
        "GetSize" => {
            if arg(1) == 0 {
                return Value(E_INVALIDARG);
            }
            put32(memory, arg(1), target.width);
            put32(memory, arg(1) + 4, target.height);
            Value(S_OK)
        }
        "Resize" => Value(resize(ctx, memory, this, target, arg(1) as u32, arg(2) as u32)),
        "GetTextAntialiasMode" => Value(u64::from(target.antialias)),
        "SetTextAntialiasMode" => {
            let mode = arg(1) as u32;
            if mode > 1 {
                return Value(E_INVALIDARG);
            }
            target.antialias = mode;
            keep(ctx, this, target);
            Value(S_OK)
        }
        "GetBitmapData" => {
            // DWRITE_BITMAP_DATA_BGRA32: width, height, pixels.
            if arg(1) == 0 {
                return Value(E_INVALIDARG);
            }
            let bits = target.dib.map_or(0, |(_, bits)| bits);
            let (w, h) = if bits == 0 { (0, 0) } else { (target.width, target.height) };
            put32(memory, arg(1), w);
            put32(memory, arg(1) + 4, h);
            put_ptr(memory, arg(1) + 8, bits);
            Value(S_OK)
        }
        _ => Value(E_NOTIMPL),
    }
}

/// Resize(width, height): a new DIB with the old one's pixels at its top
/// left, in the same DC.
fn resize(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32, mut target: Target, width: u32, height: u32) -> u64 {
    if (width, height) == (target.width, target.height) {
        return S_OK;
    }
    let dib = if width != 0 && height != 0 {
        match new_dib(ctx, memory, target.dc, width, height) {
            Some(dib) => Some(dib),
            None => return E_FAIL,
        }
    } else {
        None
    };
    if let (Some((_, from)), Some((_, to))) = (target.dib, dib) {
        let (old_w, old_h) = (target.width as usize, target.height as usize);
        let row = old_w.min(width as usize) * 4;
        for y in 0..old_h.min(height as usize) {
            if let Some(bytes) = memory.read_bytes(from + (y * old_w * 4) as u32, row) {
                let _ = memory.write_bytes(to + (y * width as usize * 4) as u32, &bytes);
            }
        }
    }
    match dib {
        Some((bitmap, _)) => {
            let previous = gdi(ctx, memory, "SelectObject", &[target.dc, bitmap]);
            if target.dib.is_none() {
                target.first = previous;
            }
        }
        None if target.dib.is_some() => {
            gdi(ctx, memory, "SelectObject", &[target.dc, target.first]);
        }
        None => {}
    }
    if let Some((old, _)) = target.dib {
        gdi(ctx, memory, "DeleteObject", &[old]);
    }
    target.dib = dib;
    target.width = width;
    target.height = height;
    keep(ctx, this, target);
    S_OK
}

/// The rendering mode of rendering parameters (OTW's; a program's own
/// are taken as the default).
fn rendering_mode(ctx: &ApiContext, params: u64) -> u32 {
    match object_in(ctx, params) {
        Some((Object::Params { mode, .. }, _)) => mode,
        _ => 0,
    }
}

/// DrawGlyphRun: the run blended into the target's pixels, its black box
/// written at `rect`.
#[allow(clippy::too_many_arguments)]
fn draw_glyph_run(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: &Target, origin: (f32, f32), run: u64, params: u64, colour: u32, rect: u64) -> u64 {
    let face = if run == 0 { 0 } else { read_ptr(memory, run) };
    if run == 0 || params == 0 || face == 0 {
        put_rect(memory, rect, [0; 4]);
        return E_INVALIDARG;
    }
    let Some((_, bits)) = target.dib else { return S_OK };
    let Some(rendered) = render_run(ctx, memory, run, target.pixels_per_dip, target.transform, origin) else {
        put_rect(memory, rect, [0; 4]);
        return E_INVALIDARG;
    };
    let width = (rendered.right - rendered.left).max(0) as usize;
    let coverage = if rendering_mode(ctx, params) == 1 { aliased_coverage(&rendered.coverage, width) } else { rendered.coverage.clone() };
    let ink = ink_box(&coverage, width, rendered.left, rendered.top);
    let empty = || {
        let m = &target.transform;
        let (x, y) = (origin.0 * target.pixels_per_dip, origin.1 * target.pixels_per_dip);
        let (x, y) = (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
        let (x, y) = ((x + 0.5).floor() as i32, (y + 0.5).floor() as i32);
        [x, y, x, y]
    };
    put_rect(memory, rect, ink.unwrap_or_else(empty));
    if ink.is_none() {
        return S_OK;
    }
    blend(memory, bits, (target.width, target.height), &coverage, width, (rendered.left, rendered.top), colour, target.antialias == 1);
    S_OK
}

/// The pixels of `coverage` (rows `width` wide, its first at `left`,
/// `top`) with ink: left, top, right, bottom; None for none.
pub(super) fn ink_box(coverage: &[u8], width: usize, left: i32, top: i32) -> Option<[i32; 4]> {
    let mut found: Option<[i32; 4]> = None;
    for (i, _) in coverage.iter().enumerate().filter(|(_, &c)| c != 0) {
        let (x, y) = (left + (i % width) as i32, top + (i / width) as i32);
        found = Some(match found {
            None => [x, y, x + 1, y + 1],
            Some([l, t, r, b]) => [l.min(x), t.min(y), r.max(x + 1), b.max(y + 1)],
        });
    }
    found
}

/// One channel from `dst` toward `src` by coverage `c` (of 255).
fn mix(dst: u8, src: u8, c: u8) -> u8 {
    let (d, s, c) = (i32::from(dst), i32::from(src), i32::from(c));
    (d + ((s - d) * c + 127 * (s - d).signum()) / 255) as u8
}

/// Coverage blended into a top-down 32-bit DIB of `size` at `bits`, in
/// the COLORREF `colour`: its alpha bytes too when `grayscale` (the
/// colour opaque), else kept.
#[allow(clippy::too_many_arguments)]
pub(super) fn blend(memory: &mut dyn GuestMemory, bits: u32, size: (u32, u32), coverage: &[u8], width: usize, at: (i32, i32), colour: u32, grayscale: bool) {
    if width == 0 {
        return;
    }
    let (w, h) = (i64::from(size.0), i64::from(size.1));
    let src = [(colour >> 16) as u8, (colour >> 8) as u8, colour as u8, 0xFF];
    let rows = coverage.len() / width;
    let (x0, x1) = (i64::from(at.0).max(0), (i64::from(at.0) + width as i64).min(w));
    if x0 >= x1 {
        return;
    }
    for row in 0..rows {
        let y = i64::from(at.1) + row as i64;
        if y < 0 || y >= h {
            continue;
        }
        let line = &coverage[row * width..(row + 1) * width];
        let from = (x0 - i64::from(at.0)) as usize;
        let cells = &line[from..from + (x1 - x0) as usize];
        if cells.iter().all(|&c| c == 0) {
            continue;
        }
        let va = bits + ((y * w + x0) * 4) as u32;
        let Some(mut pixels) = memory.read_bytes(va, cells.len() * 4) else { continue };
        for (k, &c) in cells.iter().enumerate() {
            let px = &mut pixels[k * 4..k * 4 + 4];
            for ch in 0..if grayscale { 4 } else { 3 } {
                px[ch] = mix(px[ch], src[ch], c);
            }
        }
        let _ = memory.write_bytes(va, &pixels);
    }
}

#[cfg(test)]
#[path = "target_tests.rs"]
mod tests;
