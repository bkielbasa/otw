//! Direct2D's compatible render targets and bitmaps (#2909): Scintilla
//! draws its margin's pattern and its buffered lines into a target of its
//! own and draws that target's bitmap. What Windows does, measured by
//! `d2d2909.cpp`: such a target is BGRA premultiplied, of its window
//! target's size unless asked otherwise; a size in DIPs takes the pixels
//! that hold it, and its DPI says so.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A bitmap: whose pixels (BGRA or A8 rows of its width), and the target
/// kept alive for them (none for one of its own).
#[derive(Clone, Debug, PartialEq)]
pub(in crate::win32::dwrite) struct Bitmap {
    pub(super) factory: u32,
    pub(super) buffer: u32,
    pub(super) held: u32,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) format: u32,
    pub(super) alpha: u32,
    pub(super) dpi: (f32, f32),
}

fn bytes_per_pixel(format: u32) -> usize {
    if format == A8 { 1 } else { 4 }
}

/// CreateCompatibleRenderTarget(&size?, &pixel size?, &format?, options,
/// &target).
fn compatible(ctx: &ApiContext, memory: &mut dyn GuestMemory, parent: &Target, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let out = arg(5);
    if out == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out, 0);
    let size = if arg(1) == 0 { None } else { floats::<2>(memory, arg(1)) };
    let pixels = (arg(2) != 0).then(|| (read32(memory, arg(2)), read32(memory, arg(2) + 4)));
    let dips = |pixels: u32, dpi: f32| pixels as f32 * 96.0 / dpi;
    let (width, height) = match (pixels, size) {
        (Some(pixels), _) => pixels,
        (None, Some([w, h])) => ((w * parent.dpi.0 / 96.0).ceil().max(0.0) as u32, (h * parent.dpi.1 / 96.0).ceil().max(0.0) as u32),
        (None, None) => (parent.width, parent.height),
    };
    let size = size.unwrap_or([dips(parent.width, parent.dpi.0), dips(parent.height, parent.dpi.1)]);
    let dpi = if size[0] > 0.0 && size[1] > 0.0 { (width as f32 * 96.0 / size[0], height as f32 * 96.0 / size[1]) } else { parent.dpi };
    let (mut format, mut alpha) = (BGRA, PREMULTIPLIED);
    if arg(3) != 0 {
        let asked = (read32(memory, arg(3)), read32(memory, arg(3) + 4));
        if asked.0 == A8 {
            format = A8;
        }
        if asked.1 == IGNORE && format == BGRA {
            alpha = IGNORE;
        }
    }
    if !window::fits(width, height) {
        return E_INVALIDARG;
    }
    add_ref(ctx, parent.factory);
    let target = Target { dpi, ..Target::new(parent.factory, Backing::Compatible, width, height, format, alpha) };
    let made = new_object(ctx, memory, Object::Target(target));
    window::new_buffer(ctx, made, width, height, bytes_per_pixel(format));
    write_ptr(memory, out, u64::from(made));
    S_OK
}

/// CreateBitmap(size by value, data, pitch, &properties, &bitmap).
fn from_memory(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: &Target, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let out = arg(5);
    if out == 0 || arg(4) == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out, 0);
    let (width, height) = (arg(1) as u32, (arg(1) >> 32) as u32);
    // D2D1_BITMAP_PROPERTIES: format, alpha mode, DPI.
    let (format, alpha) = (read32(memory, arg(4)), read32(memory, arg(4) + 4));
    if !window::fits(width, height) || !(format == BGRA || format == A8) {
        return E_INVALIDARG;
    }
    let row = width as usize * bytes_per_pixel(format);
    let mut pixels = Vec::with_capacity(row * height as usize);
    for y in 0..height {
        let read = if arg(2) == 0 { None } else { memory.read_bytes_at(arg(2) + u64::from(y) * u64::from(arg(3) as u32), row) };
        pixels.extend(read.unwrap_or_else(|| vec![0; row]));
    }
    add_ref(ctx, target.factory);
    let made = new_object(ctx, memory, Object::Bitmap(Bitmap { factory: target.factory, buffer: 0, held: 0, width, height, format, alpha, dpi: target.dpi }));
    set_object(ctx, u64::from(made), Object::Bitmap(Bitmap { factory: target.factory, buffer: made, held: 0, width, height, format, alpha, dpi: target.dpi }));
    ctx.shared.borrow_mut().ext.get_mut::<State>().buffers.insert(made, pixels);
    write_ptr(memory, out, u64::from(made));
    S_OK
}

/// What ID2D1BitmapRenderTarget adds: GetBitmap(&bitmap).
pub(super) fn get_bitmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, target: &Target, out: u64) {
    if out == 0 {
        return;
    }
    let held = this as u32;
    add_ref(ctx, held);
    add_ref(ctx, target.factory);
    let bitmap = Bitmap { factory: target.factory, buffer: held, held, width: target.width, height: target.height, format: target.format, alpha: target.alpha, dpi: target.dpi };
    let made = new_object(ctx, memory, Object::Bitmap(bitmap));
    write_ptr(memory, out, u64::from(made));
}

/// DrawBitmap(bitmap, &destination?, FLOAT opacity, interpolation,
/// &source?): each pixel takes the source's nearest one, source over.
fn draw(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, target: &Target, a: &[u64]) {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let Some(Object::Bitmap(bitmap)) = object(ctx, arg(1)) else { return };
    let opacity = float_arg(memory, a, 3, 0).clamp(0.0, 1.0);
    let scale = (bitmap.dpi.0 / 96.0, bitmap.dpi.1 / 96.0);
    let whole = [0.0, 0.0, bitmap.width as f32 / scale.0, bitmap.height as f32 / scale.1];
    let destination = shapes::rect_at(memory, arg(2)).unwrap_or(whole);
    let source = shapes::rect_at(memory, arg(5)).unwrap_or(whole);
    let Some(pixels) = ctx.shared.borrow().ext.get::<State>().buffers.get(&bitmap.buffer).cloned() else { return };
    let (from, to) = (shapes::place(target, (destination[0], destination[1])), shapes::place(target, (destination[2], destination[3])));
    let bpp = bytes_per_pixel(bitmap.format);
    let clips = target.clips.clone();
    let out_bpp = bytes_per_pixel(target.format);
    with_pixels(ctx, memory, this, target, |bytes, stride| {
        let first = |v: f32| (v - 0.5).ceil().max(0.0) as u32;
        for y in first(from.1)..first(to.1).min(target.height) {
            for x in first(from.0)..first(to.0).min(target.width) {
                // The source's pixel under this one's centre.
                let u = (x as f32 + 0.5 - from.0) / (to.0 - from.0);
                let v = (y as f32 + 0.5 - from.1) / (to.1 - from.1);
                let sx = ((source[0] + u * (source[2] - source[0])) * scale.0).floor();
                let sy = ((source[1] + v * (source[3] - source[1])) * scale.1).floor();
                if sx < 0.0 || sy < 0.0 || sx >= bitmap.width as f32 || sy >= bitmap.height as f32 {
                    continue;
                }
                let at = (sy as usize * bitmap.width as usize + sx as usize) * bpp;
                let Some(src) = pixels.get(at..at + bpp) else { continue };
                let out = y as usize * stride + x as usize * out_bpp;
                if let Some(px) = bytes.get_mut(out..out + out_bpp) {
                    over(px, src, bitmap.alpha, opacity * shapes::left_by(&clips, x as i32, y as i32));
                }
            }
        }
    });
}

/// A bitmap brush: the bitmap (a reference held), how it goes on past its
/// edges along x and y (D2D1_EXTEND_MODE: clamp, wrap, mirror), and the
/// brush's opacity and transform.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::win32::dwrite) struct BitmapBrush {
    pub(super) factory: u32,
    pub(super) bitmap: u32,
    pub(super) extend: (u32, u32),
    pub(super) opacity: f32,
    pub(super) transform: [f32; 6],
}

/// CreateBitmapBrush(bitmap, &brush properties?, &properties?, &brush).
fn create_brush(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: &Target, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let out = arg(4);
    if out == 0 {
        return E_INVALIDARG;
    }
    write_ptr(memory, out, 0);
    if !matches!(object(ctx, arg(1)), Some(Object::Bitmap(_))) {
        return E_INVALIDARG;
    }
    let extend = if arg(2) == 0 { (0, 0) } else { (read32(memory, arg(2)), read32(memory, arg(2) + 4)) };
    let (opacity, transform) = match floats::<7>(memory, arg(3)).filter(|_| arg(3) != 0) {
        Some(p) => (p[0], [p[1], p[2], p[3], p[4], p[5], p[6]]),
        None => (1.0, IDENTITY),
    };
    add_ref(ctx, arg(1) as u32);
    add_ref(ctx, target.factory);
    let brush = BitmapBrush { factory: target.factory, bitmap: arg(1) as u32, extend, opacity, transform };
    let made = new_object(ctx, memory, Object::BitmapBrush(brush));
    write_ptr(memory, out, u64::from(made));
    S_OK
}

/// ID2D1BitmapBrush's methods.
pub(super) fn brush_method(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, mut brush: BitmapBrush, method: &str, a: &[u64]) -> Reply {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    match method {
        "SetOpacity" => brush.opacity = float_arg(memory, a, 1, 0),
        "GetOpacity" => return Reply::Float(brush.opacity),
        "SetTransform" => brush.transform = floats::<6>(memory, arg(1)).unwrap_or(brush.transform),
        "GetTransform" => put_floats(memory, arg(1), &brush.transform),
        "SetExtendModeX" => brush.extend.0 = arg(1) as u32,
        "SetExtendModeY" => brush.extend.1 = arg(1) as u32,
        "GetExtendModeX" => return Reply::Value(brush.extend.0.into()),
        "GetExtendModeY" => return Reply::Value(brush.extend.1.into()),
        _ => {
            if traced() {
                eprintln!("[d2d] BitmapBrush.{method} is not implemented");
            }
        }
    }
    set_object(ctx, this, Object::BitmapBrush(brush));
    Reply::Value(0)
}

/// The bitmap's pixel along one axis for position `at`, past its `size` as
/// the extend mode has it.
fn extended(at: f32, size: u32, mode: u32) -> usize {
    let (at, size) = (at.floor() as i64, i64::from(size.max(1)));
    (match mode {
        1 => at.rem_euclid(size),
        2 => {
            let turn = at.rem_euclid(2 * size);
            turn.min(2 * size - 1 - turn)
        }
        _ => at.clamp(0, size - 1),
    }) as usize
}

/// The shape covered as `coverage` (rows `width` wide from `at`) filled
/// with a bitmap brush, the bitmap placed by the brush's transform and then
/// the target's, each pixel the nearest one's.
pub(super) fn paint_brush(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, target: &Target, brush: &BitmapBrush, coverage: &[u8], width: usize, at: (i32, i32)) {
    let Some(Object::Bitmap(bitmap)) = object(ctx, brush.bitmap.into()) else { return };
    let Some(pixels) = ctx.shared.borrow().ext.get::<State>().buffers.get(&bitmap.buffer).cloned() else { return };
    let undo = |m: [f32; 6], p: (f32, f32)| {
        let det = m[0] * m[3] - m[1] * m[2];
        let (x, y) = (p.0 - m[4], p.1 - m[5]);
        ((m[3] * x - m[2] * y) / det, (m[0] * y - m[1] * x) / det)
    };
    let scale = (bitmap.dpi.0 / 96.0, bitmap.dpi.1 / 96.0);
    let bpp = bytes_per_pixel(bitmap.format);
    let out_bpp = bytes_per_pixel(target.format);
    with_pixels(ctx, memory, this, target, |bytes, stride| {
        for (i, &covered) in coverage.iter().enumerate() {
            let (x, y) = (at.0 + (i % width) as i32, at.1 + (i / width) as i32);
            if covered == 0 || x < 0 || y < 0 || x as u32 >= target.width || y as u32 >= target.height {
                continue;
            }
            let dips = ((x as f32 + 0.5) * 96.0 / target.dpi.0, (y as f32 + 0.5) * 96.0 / target.dpi.1);
            let (u, v) = undo(brush.transform, undo(target.transform, dips));
            if !(u.is_finite() && v.is_finite()) {
                continue;
            }
            let from = extended(v * scale.1, bitmap.height, brush.extend.1) * bitmap.width as usize + extended(u * scale.0, bitmap.width, brush.extend.0);
            let out = y as usize * stride + x as usize * out_bpp;
            if let (Some(src), Some(px)) = (pixels.get(from * bpp..from * bpp + bpp), bytes.get_mut(out..out + out_bpp)) {
                over(px, src, bitmap.alpha, brush.opacity.clamp(0.0, 1.0) * f32::from(covered) / 255.0);
            }
        }
    });
}

/// A bitmap's pixel `src` (premultiplied) over the target's, `k` of it.
fn over(px: &mut [u8], src: &[u8], source_alpha: u32, k: f32) {
    let last = src.len() - 1;
    let alpha = if source_alpha == IGNORE { 1.0 } else { f32::from(src[last]) / 255.0 } * k;
    let one = px.len() == 1;
    for (channel, d) in px.iter_mut().enumerate() {
        let s = if one || channel == 3 { alpha * 255.0 } else { f32::from(src[channel.min(last)]) * k };
        *d = (s + f32::from(*d) * (1.0 - alpha) + 0.5).min(255.0) as u8;
    }
}

/// The render target's methods here: false when `method` is none of them.
pub(super) fn target_method(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, target: &mut Target, method: &str, a: &[u64]) -> Option<u64> {
    match method {
        "CreateCompatibleRenderTarget" => Some(compatible(ctx, memory, target, a)),
        "CreateBitmap" => Some(from_memory(ctx, memory, target, a)),
        "CreateBitmapBrush" => Some(create_brush(ctx, memory, target, a)),
        "DrawBitmap" => {
            if target.drawing {
                draw(ctx, memory, this, target, a);
            } else {
                target.error = D2DERR_WRONG_STATE;
                set_object(ctx, this, Object::Target(target.clone()));
            }
            Some(0)
        }
        "GetBitmap" if target.backing == Backing::Compatible => {
            get_bitmap(ctx, memory, this, target, a.get(1).copied().unwrap_or(0));
            Some(0)
        }
        _ => None,
    }
}

/// ID2D1Bitmap's methods.
pub(super) fn method(memory: &mut dyn GuestMemory, bitmap: &Bitmap, method: &str, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    match method {
        "GetPixelFormat" => returned(memory, arg(1), &[bitmap.format, bitmap.alpha]),
        "GetPixelSize" => returned(memory, arg(1), &[bitmap.width, bitmap.height]),
        "GetSize" => {
            let (w, h) = (bitmap.width as f32 * 96.0 / bitmap.dpi.0, bitmap.height as f32 * 96.0 / bitmap.dpi.1);
            returned(memory, arg(1), &[w.to_bits(), h.to_bits()])
        }
        "GetDpi" => {
            put_floats(memory, arg(1), &[bitmap.dpi.0]);
            put_floats(memory, arg(2), &[bitmap.dpi.1]);
            0
        }
        _ => {
            if traced() {
                eprintln!("[d2d] Bitmap.{method} is not implemented");
            }
            E_NOTIMPL
        }
    }
}
