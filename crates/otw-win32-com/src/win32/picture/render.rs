//! IPicture::Render: bitmaps, icons and metafiles drawn into a rectangle.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// `Render(dc, x, y, cx, cy, xSrc, ySrc, cxSrc, cySrc, &bounds)`: the
/// part of the picture at (xSrc, ySrc) HIMETRIC, from its bottom, of
/// (cxSrc, cySrc) HIMETRIC (cySrc negative: downwards), drawn into the
/// rectangle of `dc` at (x, y), (cx, cy) in its units.
#[allow(clippy::too_many_arguments)]
pub(super) fn render(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, dc: u32, x: i32, y: i32, cx: i32, cy: i32, src: (i32, i32, i32, i32)) -> u64 {
    if cx == 0 || cy == 0 || src.2 == 0 || src.3 == 0 {
        return CTL_E_INVALIDPROPERTYVALUE;
    }
    let handle = get(memory, object, Field::Handle);
    let (width, height) = (get(memory, object, Field::Width) as i32, get(memory, object, Field::Height) as i32);
    let (hm_width, hm_height) = (get(memory, object, Field::HimetricWidth) as i32, get(memory, object, Field::HimetricHeight) as i32);
    match get(memory, object, Field::Type) as i32 {
        PICTYPE_BITMAP => {
            if hm_width == 0 || hm_height == 0 {
                return E_FAIL;
            }
            let (xs, ys, cxs, cys) = src;
            let sx = mul_div(xs, width, hm_width);
            let sy = height - mul_div(ys, height, hm_height);
            let sw = mul_div(cxs, width, hm_width);
            let sh = -mul_div(cys, height, hm_height);
            let Some(source) = api(ctx, memory, "GDI32.dll", "CreateCompatibleDC", &[dc]).filter(|&d| d != 0) else { return E_FAIL };
            let (xor, mask) = (get(memory, object, Field::Xor), get(memory, object, Field::Mask));
            let blit = |memory: &mut dyn GuestMemory, bitmap: u32, rop: u32| {
                api(ctx, memory, "GDI32.dll", "SelectObject", &[source, bitmap]);
                api(ctx, memory, "GDI32.dll", "StretchBlt", &[dc, x as u32, y as u32, cx as u32, cy as u32, source, sx as u32, sy as u32, sw as u32, sh as u32, rop]).unwrap_or(0)
            };
            let previous = api(ctx, memory, "GDI32.dll", "GetCurrentObject", &[source, 7]).unwrap_or(0);
            let drawn = if mask != 0 {
                // A transparent one (Wine's render_masked_bitmap): the mask
                // ANDed (its white the DC's background colour, white), then
                // the colours ORed.
                api(ctx, memory, "GDI32.dll", "SetBkColor", &[dc, 0xFF_FFFF]);
                api(ctx, memory, "GDI32.dll", "SetTextColor", &[dc, 0]);
                blit(memory, mask, 0x0088_00C6) & blit(memory, xor, 0x00EE_0086)
            } else {
                blit(memory, handle, 0x00CC_0020)
            };
            api(ctx, memory, "GDI32.dll", "SelectObject", &[source, previous]);
            api(ctx, memory, "GDI32.dll", "DeleteDC", &[source]);
            if drawn != 0 { S_OK } else { E_FAIL }
        }
        // DI_NORMAL.
        PICTYPE_ICON => match api(ctx, memory, "USER32.dll", "DrawIconEx", &[dc, x as u32, y as u32, handle, cx as u32, cy as u32, 0, 0, 3]) {
            Some(drawn) if drawn != 0 => S_OK,
            _ => E_FAIL,
        },
        PICTYPE_ENHMETAFILE => {
            let rect = alloc(ctx, 16);
            if rect == 0 {
                return E_FAIL;
            }
            for (i, v) in [x, y, x + cx, y + cy].iter().enumerate() {
                let _ = memory.write_u32(rect + 4 * i as u32, *v as u32);
            }
            let drawn = api(ctx, memory, "GDI32.dll", "PlayEnhMetaFile", &[dc, handle, rect]).unwrap_or(0);
            ctx.shared.borrow_mut().heap.free(rect);
            if drawn != 0 { S_OK } else { E_FAIL }
        }
        PICTYPE_METAFILE => {
            render_metafile(ctx, memory, dc, handle, hm_height, (x, y, cx, cy), src);
            S_OK
        }
        // Nothing to draw.
        PICTYPE_UNINITIALIZED | PICTYPE_NONE => S_OK,
        _ => E_UNEXPECTED,
    }
}

/// A Windows metafile drawn as Windows (and Wine) draws one: the DC's
/// window the source rectangle in HIMETRIC (its y from the top, so upside
/// down), its viewport the destination, the metafile played (its own
/// window records then say where its drawing is), and the DC's mapping
/// put back.
fn render_metafile(ctx: &ApiContext, memory: &mut dyn GuestMemory, dc: u32, handle: u32, height: i32, (x, y, cx, cy): (i32, i32, i32, i32), (xs, ys, cxs, cys): (i32, i32, i32, i32)) {
    let saved = alloc(ctx, 32);
    if saved == 0 {
        return;
    }
    let gdi = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| api(ctx, memory, "GDI32.dll", name, args).unwrap_or(0);
    let u = |v: i32| v as u32;
    // MM_ANISOTROPIC.
    let mode = gdi(memory, "SetMapMode", &[dc, 8]);
    gdi(memory, "SetWindowOrgEx", &[dc, u(xs), u(height - ys), saved]);
    gdi(memory, "SetWindowExtEx", &[dc, u(cxs), u(-cys), saved + 8]);
    gdi(memory, "SetViewportOrgEx", &[dc, u(x), u(y), saved + 16]);
    gdi(memory, "SetViewportExtEx", &[dc, u(cx), u(cy), saved + 24]);
    gdi(memory, "PlayMetaFile", &[dc, handle]);
    let point = |memory: &mut dyn GuestMemory, at: u32| (read_u32(memory, u64::from(at)), read_u32(memory, u64::from(at) + 4));
    let (window_org, window_ext, viewport_org, viewport_ext) = (point(memory, saved), point(memory, saved + 8), point(memory, saved + 16), point(memory, saved + 24));
    gdi(memory, "SetWindowExtEx", &[dc, window_ext.0, window_ext.1, 0]);
    gdi(memory, "SetWindowOrgEx", &[dc, window_org.0, window_org.1, 0]);
    gdi(memory, "SetViewportExtEx", &[dc, viewport_ext.0, viewport_ext.1, 0]);
    gdi(memory, "SetViewportOrgEx", &[dc, viewport_org.0, viewport_org.1, 0]);
    gdi(memory, "SetMapMode", &[dc, mode]);
    ctx.shared.borrow_mut().heap.free(saved);
}
