//! Objects made and described: pens, packed DIBs, object types and regions from region data.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A packed DIB (a BITMAPINFO and its bits after it, as
/// CreateDIBPatternBrushPt takes it) as a surface.
/// (`va` whole: a 64-bit program's above 4 GiB, #2028.)
pub(super) fn packed_dib_surface(memory: &mut dyn GuestMemory, va: u64, usage: u32) -> Option<Surface> {
    let info = read_dib_info(memory, va, usage, &default_palette())?;
    let table = if info.bpp <= 8 { info.color_count as u64 * if usage == 1 { 2 } else { 4 } } else { 0 };
    let bits = memory.read_bytes_at(info.table_va + table, info.image_size()).unwrap_or_default();
    let mut surface = Surface::new(info.width.abs(), info.height.abs(), 24);
    decode_dib(&info, &bits, &mut surface, 0, info.height.unsigned_abs() as usize);
    Some(surface)
}

/// A copy of a bitmap for a pattern brush, a DIB section's with what the
/// program wrote through its pointer (#2261). None: no bitmap.
pub(super) fn pattern_bitmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, bitmap: u32) -> Option<Surface> {
    let mut shared = ctx.shared.borrow_mut();
    sync_in(memory, &mut shared, bitmap);
    shared.gdi.bitmap_surface(bitmap).cloned()
}

/// The brush a LOGBRUSH describes (its style, colour and lbHatch whole),
/// with the style and colour GetObject gives of a pen made with it. None:
/// Windows makes none (BS_NULL is the caller's; BS_INDEXED, the 8x8 DIB
/// patterns, a hatch from HS_API_MAX on, a bitmap or DIB that is not
/// there; ctl2261.c `brush`, #2261).
pub(super) fn log_brush(ctx: &ApiContext, memory: &mut dyn GuestMemory, style: u32, color: u32, hatch: u64) -> Option<(u32, u32, Brush)> {
    let handle = hatch as u32;
    Some(match style {
        0 => (0, color, Brush::Solid(color)),
        // A hatch past HS_DIAGCROSS (up to HS_API_MAX) is solid.
        2 if handle <= 5 => (2, color, Brush::Hatch(handle, color)),
        2 if handle < 12 => (0, color, Brush::Solid(color)),
        // BS_PATTERN, BS_PATTERN8X8: the bitmap's copy.
        3 | 7 => (3, 0, Brush::Pattern(pattern_bitmap(ctx, memory, handle)?)),
        // BS_DIBPATTERN (a global handle) and BS_DIBPATTERNPT: a packed
        // DIB, lbColor saying what its colours are; GetObject says
        // BS_DIBPATTERNPT of a pen's.
        5 | 6 => {
            let moveable = if style == 5 { ctx.shared.borrow().heap.global_data(handle).map(|(data, _)| u64::from(data)) } else { None };
            (6, 0, Brush::Pattern(packed_dib_surface(memory, moveable.unwrap_or(hatch), color)?))
        }
        _ => return None,
    })
}

/// CreatePen and CreatePenIndirect. PS_NULL is the stock NULL_PEN; a
/// style past PS_INSIDEFRAME is a solid pen (Wine's pen.c,
/// test_logpen, from Windows); the width is its size.
pub(super) fn create_pen(ctx: &ApiContext, style: u32, width: i32, color: u32) -> u32 {
    let kind = style & gdipen::PS_STYLE_MASK;
    if kind == gdipen::PS_NULL {
        return NULL_PEN;
    }
    let kind = if kind > gdipen::PS_INSIDEFRAME { gdipen::PS_SOLID } else { kind };
    ctx.shared.borrow_mut().gdi.insert(GdiObject::Pen(Pen::plain(kind, width.saturating_abs(), color)))
}

/// ExtCreatePen(style, width, &LOGBRUSH, count, entries) (#304): the
/// whole style kept, with the brush and the user style, and the checks
/// Windows makes (Wine's pen.c: test_logpen, test_brush_pens,
/// test_ps_userstyle; its win32u NtGdiExtCreatePen).
pub(super) fn ext_create_pen(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    use gdipen::*;
    use crate::win32::GuestMemoryAt;
    let (style, width, count) = (args[0], args[1], args[3]);
    // The LOGBRUSH and the entries at their whole addresses: a 64-bit
    // program's may be above 4 GiB (#2375).
    let (lb, entries_va) = (crate::win32::x64::whole_arg(ctx, args, 2), crate::win32::x64::whole_arg(ctx, args, 4));
    let invalid = || {
        ctx.shared.borrow_mut().last_error = 87;
        0
    };
    let brush_style = memory.read_u32_at(lb).unwrap_or(0);
    let color = memory.read_u32_at(lb + 4).unwrap_or(0);
    // lbHatch is pointer-sized: a packed DIB's address whole, a hatch or
    // a bitmap's handle its low half.
    let pattern = memory.read_ptr_at(lb + 8).unwrap_or(0);
    let hatch = pattern as u32;
    let geometric = style & PS_TYPE_MASK == PS_GEOMETRIC;
    let kind = style & PS_STYLE_MASK;
    if (count != 0 || entries_va != 0) && kind != PS_USERSTYLE {
        return invalid();
    }
    let mut entries = Vec::new();
    match kind {
        PS_NULL => return NULL_PEN,
        0..=4 => {}
        PS_USERSTYLE => {
            // A count of none (or a negative one) fails without an error.
            if count as i32 <= 0 {
                return 0;
            }
            if count > 16 || entries_va == 0 {
                return invalid();
            }
            entries = (0..count).map(|i| memory.read_u32_at(entries_va + 4 * u64::from(i)).unwrap_or(0)).collect();
            if geometric && (entries.iter().all(|&e| e == 0) || entries.iter().any(|&e| (e as i32) < 0)) {
                return invalid();
            }
        }
        // Geometric pens only.
        PS_INSIDEFRAME if geometric => {}
        // Cosmetic pens only.
        PS_ALTERNATE if !geometric => {}
        _ => return invalid(),
    }
    if geometric {
        if brush_style == 1 {
            return NULL_PEN;
        }
    } else if width != 1 || brush_style != 0 {
        return invalid();
    }
    // (The state is let go before the failure's error is set: a pattern
    // that is no bitmap stopped OTW itself, #2229.)
    let Some((brush_style, color, brush)) = log_brush(ctx, memory, brush_style, color, pattern) else { return invalid() };
    let pen = Pen { style, width: (width as i32).saturating_abs(), color, ext: Some(Box::new(ExtPen { brush_style, hatch, brush, entries })) };
    ctx.shared.borrow_mut().gdi.insert(GdiObject::Pen(pen))
}

/// GetObject of a pen (Wine's win32u PEN_GetObject; pen.c's
/// test_logpen): a LOGPEN (16 bytes), or an extended pen's EXTLOGPEN
/// (with its pointer-sized elpHatch) and style entries. Too small a
/// buffer gets nothing.
pub(super) fn pen_object_bytes(pen: &Pen, size: usize, x64: bool) -> Option<Vec<u8>> {
    let words = |v: &[u32]| v.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
    // EXTLOGPEN's size (with its one style entry), and where the entries
    // start.
    let (extlogpen, entries_at) = if x64 { (32, 28) } else { (28, 24) };
    let Some(ext) = &pen.ext else {
        if size < 16 {
            return None;
        }
        // An EXTLOGPEN's size for the null pen gets one (width 0).
        if pen.style & 0xF == gdipen::PS_NULL && size == extlogpen {
            let mut b = words(&[pen.style, 0, 0, pen.color]);
            if x64 {
                b.extend([0; 4]);
                b.extend(0u64.to_le_bytes());
            } else {
                b.extend(0u32.to_le_bytes());
            }
            b.extend(words(&[0]));
            b.resize(extlogpen, 0);
            return Some(b);
        }
        return Some(words(&[pen.style, pen.width as u32, 0, pen.color]));
    };
    let mut b = words(&[pen.style, pen.width as u32, ext.brush_style, pen.color]);
    if x64 {
        b.extend((ext.hatch as u64).to_le_bytes());
    } else {
        b.extend(ext.hatch.to_le_bytes());
    }
    b.extend(words(&[ext.entries.len() as u32]));
    debug_assert_eq!(b.len(), entries_at);
    b.extend(words(&ext.entries));
    (size >= b.len()).then_some(b)
}

/// SetMiterLimit's limit (its bits) and the pointer for the old one: on
/// the stack in a 32-bit program, else the float is in a vector
/// register (XMM1 on x64, as the second parameter; S0 on ARM64, the
/// first float) and the pointer in the next integer one.
pub fn miter_args(memory: &mut dyn GuestMemory, args: &[u32]) -> (u32, u32) {
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    if memory.ptr_size() != 8 {
        (arg(1), arg(2))
    } else if memory.is_arm64() {
        (memory.xmm(0) as u32, arg(1))
    } else {
        (memory.xmm(1) as u32, arg(2))
    }
}

/// `GetObjectType` values.
pub(super) fn object_type(shared: &SharedState, handle: u32) -> u32 {
    // OBJ_ENHMETADC.
    if shared.gdi.emf.contains_key(&handle) {
        return 12;
    }
    // OBJ_METADC.
    if shared.gdi.wmf.contains_key(&handle) {
        return 4;
    }
    if let Some(dc) = shared.gdi.dcs.get(&handle) {
        return if matches!(dc.target, DcTarget::Memory) {
            10
        } else {
            3
        };
    }
    match shared.gdi.objects.get(&handle) {
        // OBJ_EXTPEN.
        Some(GdiObject::Pen(Pen { ext: Some(_), .. })) => 11,
        Some(GdiObject::Pen(_)) => 1,
        Some(GdiObject::Brush(_)) => 2,
        Some(GdiObject::Palette(_)) => 5,
        Some(GdiObject::Font(_)) => 6,
        Some(GdiObject::Bitmap(_)) => 7,
        Some(GdiObject::Region(_)) => 8,
        Some(GdiObject::MetaFile(_)) => 9,
        Some(GdiObject::EnhMetaFile(_)) => 13,
        // OBJ_COLORSPACE (#2261).
        None if shared.gdi.more.color_spaces.contains_key(&handle) => 14,
        None => 0,
    }
}

/// NULLREGION (1), SIMPLEREGION (2) or COMPLEXREGION (3), by the
/// region's rectangles in Windows' form: two halves of a rectangle are
/// a simple region.
pub fn region_kind(region: &Region) -> u32 {
    match region.banded().len() {
        0 => 1,
        1 => 2,
        _ => 3,
    }
}

/// `ExtCreateRegion`'s region: the RGNDATA at `data` (`size` bytes long
/// by the caller's count), its rectangles moved through the XFORM at
/// `xform` if not 0. None (the call fails) without data, with a header
/// whose dwSize is under 32, or a size under the header's. Windows does
/// not look at iType or nRgnSize, nor check that nCount rectangles fit
/// in `size` (Wine's tests: a size one byte short of the one rectangle
/// still makes it); empty and upside-down rectangles add nothing. With
/// an XFORM each rectangle is the polygon of its four corners, each
/// `x' = x * eM11 + y * eM21 + eDx`, `y' = x * eM12 + y * eM22 + eDy`
/// rounded to nearest, filled as `CreatePolygonRgn` fills.
/// (The XFORM and the data whole: a 64-bit program's above 4 GiB, #2028.)
pub(super) fn ext_create_region(memory: &mut dyn GuestMemory, xform: u64, size: u32, data: u64) -> Option<Region> {
    if data == 0 || size < 32 {
        return None;
    }
    let header = memory.read_bytes_at(data, 32)?;
    let word = |at: usize| u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]]);
    if word(0) < 32 {
        return None;
    }
    let count = word(8).min(1 << 20) as usize;
    let bytes = memory.read_bytes_at(data + 32, count * 16)?;
    let transform = if xform != 0 {
        let raw = memory.read_bytes_at(xform, 24)?;
        let f = |i: usize| f32::from_le_bytes([raw[i * 4], raw[i * 4 + 1], raw[i * 4 + 2], raw[i * 4 + 3]]) as f64;
        Some([f(0), f(1), f(2), f(3), f(4), f(5)])
    } else {
        None
    };
    let mut region = Region::empty();
    for chunk in bytes.chunks_exact(16) {
        let v = |i: usize| i32::from_le_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        let rect = Rect::new(v(0), v(1), v(2), v(3));
        if rect.left >= rect.right || rect.top >= rect.bottom {
            continue;
        }
        let part = match transform {
            None => Region::from_rect(rect),
            Some([m11, m12, m21, m22, dx, dy]) => {
                let corners = [(rect.left, rect.top), (rect.right, rect.top), (rect.right, rect.bottom), (rect.left, rect.bottom)].map(|(x, y)| {
                    let (x, y) = (x as f64, y as f64);
                    ((x * m11 + y * m21 + dx + 0.5).floor() as i32, (x * m12 + y * m22 + dy + 0.5).floor() as i32)
                });
                Region::from_spans(&gfx::polygon_spans(&corners, true))
            }
        };
        region = region.union(&part);
    }
    Some(region.normalized())
}

#[cfg(test)]
#[path = "objects_tests.rs"]
mod tests;
