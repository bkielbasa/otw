//! Blits between device contexts: BitBlt and StretchBlt's work, masks and PlgBlt.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// `BitBlt`/`StretchBlt` between two DCs; with `select`, `MaskBlt`'s
/// mask (a bitmap handle, its (x, y) and the background operation) or
/// `TransparentBlt`'s colour. `bit_blt`: BitBlt (or MaskBlt), not a
/// stretching call.
#[allow(clippy::too_many_arguments)]
pub(super) fn blit_dcs(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    dest: (i32, i32, i32, i32),
    src_dc: u32,
    src: (i32, i32, i32, i32),
    rop: u8,
    select: Select,
    bit_blt: bool,
) -> bool {
    let mask = match select {
        Select::Mask { bitmap, .. } => match mask_surface(memory, ctx, bitmap) {
            Some(mask) => Some(mask),
            None => return false,
        },
        _ => None,
    };
    let uses_source = gfx::rop_uses_source(rop)
        || matches!(select, Select::Transparent(_))
        || matches!(select, Select::Mask { background, .. } if gfx::rop_uses_source(background));
    let place = |dst: &DrawCtx, source: Option<&DrawCtx>| blit_rects(dst, source, dest, src, bit_blt, matches!(select, Select::All));
    let reach = |dst: &DrawCtx, source: Option<&DrawCtx>| Some(Reach::inside(place(dst, source).0));
    with_two_surfaces_drawing(ctx, memory, hdc, uses_source.then_some(src_dc), src, reach, |surface, clip, dst, source| {
        let (x, y, w, h) = dest;
        let (dest_rect, from) = place(dst, source.as_ref().map(|(_, info)| *info));
        let (src_x, src_y, src_w, src_h) = (from.left, from.top, from.width(), from.height());
        let src_bk = source.as_ref().map_or(0xFF_FFFF, |(_, info)| info.mono.background);
        let src_surface = source.map(|(surface, _)| surface);
        // Which source pixels make each destination pixel: Windows' own
        // rules for BitBlt and StretchBlt (#863), in the destination's
        // SetStretchBltMode; TransparentBlt's own (gfx::Stretch::Centre).
        let stretch = match select {
            Select::Transparent(_) => {
                // (Into a mapping that turns it round, both axes by
                // their exact ends: Windows, #1045.)
                let q = |v: f64| (v * 16.0 + 0.5).floor() as i64;
                let (near, far) = (dst.pt_sixteenths(x, y), dst.pt_sixteenths(x.wrapping_add(w), y.wrapping_add(h)));
                let ends = |a: f64, b: f64| (q(a.min(b)), (q(b) - q(a)).abs(), b < a);
                let (across, down) = (ends(near.0, far.0), ends(near.1, far.1));
                let turned = (across.2 || down.2) && !dst.attrs.mirrored();
                gfx::Stretch::Centre { x: turned.then_some(across), y: turned.then_some(down) }
            }
            _ => gfx::Stretch::Gdi { mode: dst.attrs.stretch_mode, by_one: true },
        };
        let fill = dst.fill.clone();
        // TransparentBlt makes a monochrome source black and white
        // whatever the destination's colours.
        let dest_colors = match select {
            Select::Transparent(_) => MonoColors { foreground: 0, background: 0xFF_FFFF },
            _ => dst.mono,
        };
        let params = BlitParams {
            dest: dest_rect,
            src_x,
            src_y,
            src_width: src_w,
            src_height: src_h,
            rop,
            fill: &fill,
            origin: dst.brush_origin(),
            dest_colors,
            src_background: src_bk,
        };
        let select = match (select, mask.as_ref()) {
            (Select::Mask { x, y, background, .. }, Some(mask)) => gfx::BlitSelect::Mask { mask, x, y, background },
            (Select::Transparent(key), _) => gfx::BlitSelect::Transparent(key),
            _ => gfx::BlitSelect::All,
        };
        let changed = gfx::blit_stretch(surface, clip, src_surface, &params, select, stretch);
        Some(changed.unwrap_or_else(|| blit_reach(clip, dest_rect)))
    })
}

/// Where a blit of `dest` (logical units of `dst`) from `src` (of
/// `source`, None for a blit without one) goes on the destination's
/// surface, and the source's pixels it takes: rectangles whose right is
/// left of their left (or bottom above their top) go backwards. `all`:
/// without a mask or a transparent colour.
fn blit_rects(dst: &DrawCtx, source: Option<&DrawCtx>, dest: (i32, i32, i32, i32), src: (i32, i32, i32, i32), bit_blt: bool, all: bool) -> (Rect, Rect) {
    let (x, y, w, h) = dest;
    // (Each extent from the mapped corners, signed; a source's from
    // its own DC's mapping, so a BitBlt between DCs that map its
    // size differently stretches: Windows, #1035.)
    let (dw, dh) = dst.extent(x, y, w, h);
    // (On a mirrored DC, mirrored and the picture reflected, #805;
    // kept as it is with LAYOUT_BITMAPORIENTATIONPRESERVED, which
    // BitBlt from a mirrored DC ignores and StretchBlt does not: as
    // Windows, #828.)
    let source_mirrored = bit_blt && source.is_some_and(|info| info.attrs.mirrored());
    let dest_rect = dst.blit_dest(x, y, dw, dh, source_mirrored);
    let Some(info) = source else {
        let dest_rect = dest_rect.normalized();
        return (dest_rect, Rect::sized(0, 0, dest_rect.width(), dest_rect.height()));
    };
    if let Some(flipped) = (bit_blt && all).then(|| dst.flipped_bit_blt(info, dest, (src.0, src.1))).flatten() {
        return flipped;
    }
    let (sw, sh) = info.extent(src.0, src.1, src.2, src.3);
    // StretchBlt (and the calls that stretch as it does): where
    // Windows puts extents of either sign (#842). BitBlt between
    // a mirrored DC and an unmirrored one goes the same way, its
    // source as wide as its destination (#863: to 18, -8 of a
    // mirrored DC from an unmirrored one's 0 is that one's first
    // pixel alone).
    if !bit_blt || info.attrs.mirrored() != dst.attrs.mirrored() || (sw, sh) != (dw, dh) {
        return mirror::stretch_rects(dst.device_extent(x, y, dw, dh, true), info.device_extent(src.0, src.1, sw, sh, false));
    }
    (dest_rect, info.blit_rect(src.0, src.1, dw, dh))
}

/// Where a blit to `dest` (its extents of either sign) inside `clip`
/// may draw.
pub(super) fn blit_reach(clip: &Region, dest: Rect) -> Rect {
    clip.intersect_rect(&dest.normalized()).bounds()
}

/// Whether the mapping of the DC `hdc` turns the logical rectangle
/// `rect` round along either axis (TransparentBlt and AlphaBlend fail on
/// such a source: Windows, #1035).
pub(super) fn source_flipped(ctx: &ApiContext, hdc: u32, rect: (i32, i32, i32, i32)) -> bool {
    let shared = ctx.shared.borrow();
    resolve(&shared, hdc).is_some_and(|s| {
        let (w, h) = s.ctx.extent(rect.0, rect.1, rect.2, rect.3);
        w < 0 || h < 0
    })
}

/// The rows of its source a blit from `sy` for `sh` rows may read: a
/// negative extent's go one further (StretchBlt's start there, #842).
pub(super) fn source_rows(sy: i32, sh: i32) -> (i32, i32) {
    (sy.min(sy + sh), sy.max(sy + sh) + i32::from(sh < 0))
}

/// A surface's width, height and bits per pixel.
pub(super) fn surface_size(shared: &SharedState, key: SurfaceKey) -> Option<(i32, i32, u16)> {
    let surface = match key {
        SurfaceKey::Window(hwnd) => shared.gdi.surfaces.get(&hwnd)?,
        SurfaceKey::Bitmap(handle) => shared.gdi.bitmap_surface(handle)?,
        SurfaceKey::Screen => &shared.gdi.screen,
    };
    Some((surface.width, surface.height, surface.bits_per_pixel))
}

/// How [`blit_dcs`] picks each pixel's operation.
#[derive(Clone, Copy)]
pub(super) enum Select {
    All,
    Mask { bitmap: u32, x: i32, y: i32, background: u8 },
    Transparent(Rgb),
}

/// A `MaskBlt` or `PlgBlt` mask: the bitmap's pixels, when it is a
/// monochrome bitmap (anything else is an error).
fn mask_surface(memory: &mut dyn GuestMemory, ctx: &ApiContext, bitmap: u32) -> Option<Surface> {
    let mut shared = ctx.shared.borrow_mut();
    let is_dib = matches!(shared.gdi.objects.get(&bitmap), Some(GdiObject::Bitmap(Bitmap { dib: Some(_), .. })));
    if is_dib {
        sync_in(memory, &mut shared, bitmap);
    }
    let surface = shared.gdi.bitmap_surface(bitmap)?;
    surface.is_mono().then(|| surface.clone())
}

/// Run `draw` on the destination DC's surface (taken out of the shared
/// state, with its clip and drawing state) and, when `src_dc` is given,
/// the source DC's (and its drawing state); `src` is the logical source
/// rectangle, of which rows a DIB section source reads. DIB sections
/// are read before and written back after, the destination's where `reach`
/// says that `draw` draws. False when a DC is missing.
pub(super) fn with_two_surfaces(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    src_dc: Option<u32>,
    src: (i32, i32, i32, i32),
    reach: impl FnOnce(&DrawCtx, Option<&DrawCtx>) -> Option<Reach>,
    draw: impl FnOnce(&mut Surface, &Region, &DrawCtx, Option<(&Surface, &DrawCtx)>),
) -> bool {
    with_two_surfaces_drawing(ctx, memory, hdc, src_dc, src, reach, |surface, clip, dst, source| {
        draw(surface, clip, dst, source);
        None
    })
}

/// [`with_two_surfaces`] of a `draw` that says which rectangle of the
/// destination it drew inside (None: anywhere), and whose `reach` tells
/// from the two DCs' states, before anything is read, where it will draw
/// (None: anywhere in the clip): of a DIB section only that part is
/// decoded and written back ([`dib_part`]).
fn with_two_surfaces_drawing(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    src_dc: Option<u32>,
    src: (i32, i32, i32, i32),
    reach: impl FnOnce(&DrawCtx, Option<&DrawCtx>) -> Option<Reach>,
    draw: impl FnOnce(&mut Surface, &Region, &DrawCtx, Option<(&Surface, &DrawCtx)>) -> Option<Rect>,
) -> bool {
    let uses_source = src_dc.is_some();
    let src_dc = src_dc.unwrap_or(0);
    // A source that is a DIB section of its own: its rows read and decoded
    // first, without the lock (#212).
    let mut decoded = uses_source
        .then(|| {
            let shared = ctx.shared.borrow();
            let dst = resolve(&shared, hdc)?;
            let s = resolve(&shared, src_dc)?;
            let handle = s.dib.filter(|_| s.key != dst.key)?;
            let (_, sy) = s.ctx.pt(src.0, src.1);
            let (_, sh) = s.ctx.extent(src.0, src.1, src.2, src.3);
            let (top, bottom) = source_rows(sy, sh);
            Some((handle, top, bottom))
        })
        .flatten()
        .and_then(|(handle, top, bottom)| sync_in_rows_unlocked(ctx, memory, handle, top, bottom));
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    flatten_for_dc(shared, hdc, false);
    if uses_source {
        flatten_for_dc(shared, src_dc, true);
        read_screen(shared, src_dc, src, 2);
    }
    let before = draw_on_screen(shared, hdc);
    let Some(dst) = resolve_to_draw(shared, hdc) else {
        return false;
    };
    let source_info = if uses_source { resolve(shared, src_dc) } else { None };
    if uses_source && source_info.is_none() {
        return false;
    }
    let told = (dst.dib.is_some() || reach::CHECKED).then(|| reach(&dst.ctx, source_info.as_ref().map(|s| &s.ctx))).flatten();
    // Of the source only the rows the blit reads.
    if let Some(s) = source_info.as_ref() {
        if let Some(handle) = s.dib {
            let (_, sy) = s.ctx.pt(src.0, src.1);
            let (_, sh) = s.ctx.extent(src.0, src.1, src.2, src.3);
            let (top, bottom) = source_rows(sy, sh);
            let height = shared.gdi.bitmap_surface(handle).map_or(0, |s| s.height);
            let wanted = (handle, top.clamp(0, height), bottom.clamp(0, height));
            let done = decoded.as_mut().is_some_and(|rows| (rows.handle, rows.top, rows.bottom) == wanted && dib_rows::give_decoded_rows(shared, rows).is_some());
            if !done {
                sync_in_rows(memory, shared, handle, top, bottom);
            }
        }
    }
    // (After the source: of a section blitted onto itself its rows decoded
    // are not to count as drawn.)
    let held = dst.dib.map(|handle| dib_part::Held::bring_in(memory, shared, handle, &dst.clip, told));
    let Some(mut surface) = take_surface(shared, dst.key) else {
        return false;
    };
    // Source surface: a copy when it is the destination surface, else
    // taken out for the blit and put back after it (a copy of a window's
    // backing store, 8 MB at 1080p, for each BitBlt: #176).
    let source_surface = source_info.as_ref().map(|s| {
        let (surface, taken) = if s.key == dst.key {
            (Some(surface.clone()), false)
        } else {
            let taken = take_surface(shared, s.key);
            let was = taken.is_some();
            (taken, was)
        };
        (surface.unwrap_or_else(|| Surface::new(0, 0, 24)), s, taken)
    });
    let work = |surface: &mut Surface| draw(surface, &dst.clip, &dst.ctx, source_surface.as_ref().map(|(surface, info, _)| (surface, &info.ctx)));
    let drawn = if held.is_some() || told.is_some() { reach::drawing(&mut surface, &dst.clip, told, work) } else { work(&mut surface) };
    put_surface(shared, dst.key, surface, drawn);
    if let Some((source, info, true)) = source_surface {
        put_back_surface(shared, info.key, source);
    }
    drawn_on_screen(shared, before);
    if let Some(held) = held {
        held.write_back(memory, shared);
    }
    true
}

/// `PlgBlt`: the source rectangle `src` (logical units of the source DC)
/// onto the parallelogram of `points` (logical units of the destination
/// DC), where the monochrome `mask` bitmap, if any, is 1.
pub(super) fn plg_blt(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    points: [(i32, i32); 3],
    src_dc: u32,
    src: (i32, i32, i32, i32),
    mask: Option<(u32, i32, i32)>,
) -> bool {
    let mask_bits = match mask {
        Some((bitmap, x, y)) => match mask_surface(memory, ctx, bitmap) {
            Some(surface) => Some((surface, x, y)),
            None => return false,
        },
        None => None,
    };
    // A parallelogram whose corners are whole pixels of a rectangle on
    // the device is StretchBlt's, pixel for pixel (Windows, #1045: in
    // MM_TEXT, a mapping that flips, and from a mapped source alike).
    let device = {
        let shared = ctx.shared.borrow();
        resolve(&shared, hdc).map(|s| points.map(|(x, y)| s.ctx.pt_sixteenths(x, y)))
    };
    if let Some([a, b, c]) = device {
        let whole = |v: f64| (v * 16.0 + 0.5).floor() as i64 % 16 == 0;
        if mask.is_none() && a.1 == b.1 && a.0 == c.0 && [a.0, a.1, b.0, c.1].into_iter().all(whole) {
            let [p, q, r] = points;
            return blit_dcs(ctx, memory, hdc, (p.0, p.1, q.0 - p.0, r.1 - p.1), src_dc, src, 0xCC, Select::All, false);
        }
    }
    let reach = |dst: &DrawCtx, _: Option<&DrawCtx>| {
        let [a, b, c] = points.map(|(x, y)| dst.pt_sixteenths(x, y));
        reach::around([a, b, c, (b.0 + c.0 - a.0, b.1 + c.1 - a.1)], 1.0)
    };
    with_two_surfaces(ctx, memory, hdc, Some(src_dc), src, reach, |surface, clip, dst, source| {
        let Some((source, info)) = source else { return };
        // (The points in sixteenths, the source's extents from its mapped
        // corners: Windows, #1035, #1045.)
        let corners = points.map(|(x, y)| dst.pt_sixteenths(x, y));
        let (sx, sy) = info.pt(src.0, src.1);
        let (sw, sh) = info.extent(src.0, src.1, src.2, src.3);
        let mask = mask_bits.as_ref().map(|(m, x, y)| (m, *x, *y));
        gfx::plg_blit(surface, clip, corners, source, (sx, sy, sw, sh), mask, dst.mono, info.mono.background);
    })
}
