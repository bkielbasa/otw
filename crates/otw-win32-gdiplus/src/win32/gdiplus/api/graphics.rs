//! Graphics: creation, transforms, clipping, state and the device context.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Graphics ─────────────────────────────────────────────────────────────

/// CoordinateSpace (world 0, page 1, device 2) to device.
fn space_to_device(g: &Graphics, space: u32) -> Matrix {
    let pf = g.page_factor();
    match space {
        0 => g.device(),
        1 => Matrix::scale(pf, pf),
        _ => IDENTITY,
    }
}

pub(super) fn graphics(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args, int: bool) -> Option<u32> {
    let h = a.u(0);
    Some(match name {
        "GdipCreateFromHDC" | "GdipCreateFromHDC2" => {
            if a.u(0) == 0 {
                return Some(OUT_OF_MEMORY);
            }
            let g = add(ctx, Object::Graphics(Graphics::new(Target::Dc { hdc: a.u(0), hwnd: 0 })));
            write_handle(memory, if name == "GdipCreateFromHDC2" { a.u(2) } else { a.u(1) }, g)
        }
        "GdipCreateFromHWND" | "GdipCreateFromHWNDICM" => {
            let hdc = gdi(ctx, memory, "USER32.dll", "GetDC", &[a.u(0)]);
            if hdc == 0 {
                return Some(OUT_OF_MEMORY);
            }
            let g = add(ctx, Object::Graphics(Graphics::new(Target::Dc { hdc, hwnd: a.u(0) })));
            write_handle(memory, a.u(1), g)
        }
        "GdipDeleteGraphics" => match remove(ctx, h) {
            Some(Object::Graphics(g)) => {
                if let Target::Image(img) = g.target {
                    // The end of a recording: the metafile is made.
                    if let Some((done, sink, file)) = image(ctx, memory, img).as_ref().and_then(metafile::finish) {
                        edit(ctx, img, |o| {
                            *o = Object::Image(done);
                            Some(OK)
                        });
                        return Some(save_to(ctx, memory, &sink, &file));
                    }
                }
                if let Target::Dc { hdc, hwnd } = g.target {
                    if hwnd != 0 {
                        gdi(ctx, memory, "USER32.dll", "ReleaseDC", &[hwnd, hdc]);
                    }
                }
                if let Some((dc, bitmap, old)) = g.dc_out {
                    gdi(ctx, memory, "GDI32.dll", "SelectObject", &[dc, old]);
                    gdi(ctx, memory, "GDI32.dll", "DeleteDC", &[dc]);
                    gdi(ctx, memory, "GDI32.dll", "DeleteObject", &[bitmap]);
                }
                OK
            }
            Some(other) => {
                ctx.shared.borrow_mut().ext.get_mut::<super::super::State>().objects.insert(h, other);
                INVALID_PARAMETER
            }
            None => INVALID_PARAMETER,
        },
        "GdipGetDC" => match graphics_of(ctx, h) {
            Some(g) => match g.target {
                Target::Dc { hdc, .. } => {
                    let _ = memory.write_ptr(a.u(1), hdc as u64);
                    OK
                }
                Target::Image(img) => {
                    if g.dc_out.is_some() {
                        return Some(OBJECT_BUSY);
                    }
                    let Some(b) = image(ctx, memory, img) else { return Some(INVALID_PARAMETER) };
                    let dc = gdi(ctx, memory, "GDI32.dll", "CreateCompatibleDC", &[0]);
                    let bitmap = gdi::insert_bitmap(ctx, to_surface(&b, 0xFF00_0000));
                    let old = gdi(ctx, memory, "GDI32.dll", "SelectObject", &[dc, bitmap]);
                    edit_graphics(ctx, h, |g| g.dc_out = Some((dc, bitmap, old)));
                    let _ = memory.write_ptr(a.u(1), dc as u64);
                    OK
                }
            },
            None => INVALID_PARAMETER,
        },
        "GdipReleaseDC" => match graphics_of(ctx, h) {
            Some(g) => {
                if let (Target::Image(img), Some((dc, bitmap, old))) = (g.target, g.dc_out) {
                    if let (Some(surface), Some(mut b)) = (gdi::bitmap_pixels(ctx, memory, bitmap), image(ctx, memory, img)) {
                        // What GDI drew: the pixels that changed, opaque.
                        let before = to_surface(&b, 0xFF00_0000);
                        for (i, (&now, &was)) in surface.pixels.iter().zip(&before.pixels).enumerate() {
                            if now != was {
                                b.pixels[i] = 0xFF00_0000 | now;
                            }
                        }
                        sync_out(memory, &b);
                        edit(ctx, img, |o| match o {
                            Object::Image(old) => {
                                *old = b;
                                Some(OK)
                            }
                            _ => None,
                        });
                    }
                    gdi(ctx, memory, "GDI32.dll", "SelectObject", &[dc, old]);
                    gdi(ctx, memory, "GDI32.dll", "DeleteDC", &[dc]);
                    gdi(ctx, memory, "GDI32.dll", "DeleteObject", &[bitmap]);
                    edit_graphics(ctx, h, |g| g.dc_out = None);
                }
                OK
            }
            None => INVALID_PARAMETER,
        },
        "GdipFlush" => OK,
        "GdipGetDpiX" | "GdipGetDpiY" => {
            write_f32(memory, a.u(1), DPI);
            OK
        }
        "GdipGetPageUnit" | "GdipGetPageScale" | "GdipGetSmoothingMode" | "GdipGetTextRenderingHint" | "GdipGetPixelOffsetMode"
        | "GdipGetCompositingMode" | "GdipGetCompositingQuality" | "GdipGetInterpolationMode" | "GdipGetTextContrast" => {
            let Some(g) = graphics_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let s = &g.state;
            match name {
                "GdipGetPageScale" => write_f32(memory, a.u(1), s.page_scale),
                _ => write_u32(
                    memory,
                    a.u(1),
                    match name {
                        "GdipGetPageUnit" => s.page_unit,
                        "GdipGetSmoothingMode" => s.smoothing,
                        "GdipGetTextRenderingHint" => s.text_hint,
                        "GdipGetPixelOffsetMode" => s.pixel_offset,
                        "GdipGetCompositingMode" => s.compositing_mode,
                        "GdipGetCompositingQuality" => s.compositing_quality,
                        "GdipGetTextContrast" => s.text_contrast,
                        _ => s.interpolation,
                    },
                ),
            }
            OK
        }
        "GdipSetPageUnit" => {
            if a.u(1) == UNIT_WORLD || a.u(1) > UNIT_MILLIMETER {
                return Some(INVALID_PARAMETER);
            }
            edit_graphics(ctx, h, |g| g.state.page_unit = a.u(1))
        }
        "GdipSetPageScale" => {
            if !(a.f(1) > 0.0) {
                return Some(INVALID_PARAMETER);
            }
            edit_graphics(ctx, h, |g| g.state.page_scale = a.f(1))
        }
        "GdipSetSmoothingMode" | "GdipSetTextRenderingHint" | "GdipSetPixelOffsetMode" | "GdipSetCompositingMode"
        | "GdipSetCompositingQuality" | "GdipSetInterpolationMode" | "GdipSetTextContrast" => {
            let v = a.u(1);
            edit_graphics(ctx, h, |g| {
                let s = &mut g.state;
                match name {
                    "GdipSetSmoothingMode" => s.smoothing = v,
                    "GdipSetTextRenderingHint" => s.text_hint = v,
                    "GdipSetPixelOffsetMode" => s.pixel_offset = v,
                    "GdipSetCompositingMode" => s.compositing_mode = v,
                    "GdipSetCompositingQuality" => s.compositing_quality = v,
                    "GdipSetTextContrast" => s.text_contrast = v,
                    // Default and LowQuality are bilinear; HighQuality is
                    // HighQualityBicubic.
                    _ => {
                        s.interpolation = match v {
                            0 | 1 => 3,
                            2 => 7,
                            v => v,
                        }
                    }
                }
            })
        }
        "GdipSetRenderingOrigin" => edit_graphics(ctx, h, |g| g.state.origin = (a.i(1), a.i(2))),
        "GdipGetRenderingOrigin" => match graphics_of(ctx, h) {
            Some(g) => {
                write_u32(memory, a.u(1), g.state.origin.0 as u32);
                write_u32(memory, a.u(2), g.state.origin.1 as u32);
                OK
            }
            None => INVALID_PARAMETER,
        },
        // ── World transform ──
        "GdipSetWorldTransform" => match matrix_of(ctx, a.u(1)) {
            Some(m) => edit_graphics(ctx, h, |g| g.state.world = m),
            None => INVALID_PARAMETER,
        },
        "GdipGetWorldTransform" => match graphics_of(ctx, h) {
            Some(g) => edit(ctx, a.u(1), |o| match o {
                Object::Matrix(m) => {
                    *m = g.state.world;
                    Some(OK)
                }
                _ => None,
            }),
            None => INVALID_PARAMETER,
        },
        "GdipResetWorldTransform" => edit_graphics(ctx, h, |g| g.state.world = IDENTITY),
        "GdipMultiplyWorldTransform" => match matrix_of(ctx, a.u(1)) {
            Some(m) => edit_graphics(ctx, h, |g| g.state.world = g.state.world.combine(&m, a.u(2) == 1)),
            None => INVALID_PARAMETER,
        },
        "GdipTranslateWorldTransform" | "GdipScaleWorldTransform" => {
            let op = if name.contains("Translate") { Matrix::translate(a.f(1), a.f(2)) } else { Matrix::scale(a.f(1), a.f(2)) };
            edit_graphics(ctx, h, |g| g.state.world = g.state.world.combine(&op, a.u(3) == 1))
        }
        "GdipRotateWorldTransform" => edit_graphics(ctx, h, |g| g.state.world = g.state.world.combine(&Matrix::rotate(a.f(1)), a.u(2) == 1)),
        // (g, dest space, source space, points, count)
        "GdipTransformPoints" | "GdipTransformPointsI" => {
            let Some(g) = graphics_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let Some(back) = space_to_device(&g, a.u(1)).invert() else { return Some(INVALID_PARAMETER) };
            let m = space_to_device(&g, a.u(2)).then(&back);
            let points: Vec<Pt> = read_points(memory, a.u(3), a.u(4), int).into_iter().map(|p| m.apply(p)).collect();
            write_points(memory, a.u(3), &points, int);
            OK
        }
        // ── States and containers ──
        "GdipSaveGraphics" | "GdipBeginContainer2" => {
            let mut id = 0;
            let container = name == "GdipBeginContainer2";
            let s = edit_graphics(ctx, h, |g| {
                id = g.next_save;
                g.next_save += 1;
                g.saved.push((id, g.state.clone()));
                if container {
                    g.state.base = g.state.world.then(&g.state.base);
                    g.state.world = IDENTITY;
                    g.state.base_clip = g.clip();
                    g.state.clip = Region::Infinite;
                }
            });
            write_u32(memory, a.u(1), id);
            s
        }
        // (g, dst rect, src rect, unit, &state)
        "GdipBeginContainer" | "GdipBeginContainerI" => {
            let (dst, src) = (read_rect(memory, a.u(1), int), read_rect(memory, a.u(2), int));
            if src.w == 0.0 || src.h == 0.0 {
                return Some(INVALID_PARAMETER);
            }
            let (sx, sy) = (dst.w / src.w, dst.h / src.h);
            let map = Matrix::translate(-src.x, -src.y).then(&Matrix::scale(sx, sy)).then(&Matrix::translate(dst.x, dst.y));
            let mut id = 0;
            let s = edit_graphics(ctx, h, |g| {
                id = g.next_save;
                g.next_save += 1;
                g.saved.push((id, g.state.clone()));
                g.state.base = map.then(&g.state.world.then(&g.state.base));
                g.state.world = IDENTITY;
                g.state.base_clip = g.clip();
                g.state.clip = Region::Infinite;
            });
            write_u32(memory, a.u(4), id);
            s
        }
        "GdipRestoreGraphics" | "GdipEndContainer" => {
            let id = a.u(1);
            edit_graphics(ctx, h, |g| {
                if let Some(pos) = g.saved.iter().position(|(i, _)| *i == id) {
                    g.state = g.saved[pos].1.clone();
                    g.saved.truncate(pos);
                }
            })
        }
        // ── Clipping ──
        "GdipSetClipRect" | "GdipSetClipRectI" => {
            let r = if int { RectF::new(a.i(1) as f32, a.i(2) as f32, a.i(3) as f32, a.i(4) as f32) } else { RectF::new(a.f(1), a.f(2), a.f(3), a.f(4)) };
            set_clip(ctx, h, Region::Rect(r), true, a.u(5))
        }
        "GdipSetClipRegion" => match region_of(ctx, a.u(1)) {
            Some(r) => set_clip(ctx, h, r, true, a.u(2)),
            None => INVALID_PARAMETER,
        },
        "GdipSetClipPath" => match path_of(ctx, a.u(1)) {
            Some(p) => set_clip(ctx, h, Region::Path(p), true, a.u(2)),
            None => INVALID_PARAMETER,
        },
        "GdipSetClipGraphics" => match graphics_of(ctx, a.u(1)) {
            Some(src) => set_clip(ctx, h, src.clip(), false, a.u(2)),
            None => INVALID_PARAMETER,
        },
        "GdipSetClipHrgn" => {
            let rects = match ctx.shared.borrow().gdi.objects.get(&a.u(1)) {
                Some(crate::win32::gdi::GdiObject::Region(r)) => r.rects.clone(),
                _ => return Some(INVALID_PARAMETER),
            };
            let mut region = Region::Empty;
            for r in rects {
                region = region.combine(region::UNION, Region::Rect(RectF::new(r.left as f32, r.top as f32, r.width() as f32, r.height() as f32))).unwrap_or(Region::Empty);
            }
            set_clip(ctx, h, region, false, a.u(2))
        }
        "GdipResetClip" => edit_graphics(ctx, h, |g| g.state.clip = Region::Infinite),
        "GdipTranslateClip" | "GdipTranslateClipI" => {
            let (dx, dy) = if int { (a.i(1) as f32, a.i(2) as f32) } else { (a.f(1), a.f(2)) };
            edit_graphics(ctx, h, |g| {
                let (vx, vy) = g.device().apply_vector((dx, dy));
                g.state.clip.translate(vx, vy);
            })
        }
        "GdipGetClip" => {
            let Some(g) = graphics_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let mut clip = g.state.clip.clone();
            if let Some(back) = g.device().invert() {
                clip.transform(&back);
            }
            edit(ctx, a.u(1), |o| match o {
                Object::Region(r) => {
                    *r = clip;
                    Some(OK)
                }
                _ => None,
            })
        }
        "GdipGetClipBounds" | "GdipGetClipBoundsI" | "GdipGetVisibleClipBounds" | "GdipGetVisibleClipBoundsI" => {
            let Some(g) = graphics_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let clip = g.clip();
            let mut b = clip.bounds();
            if name.contains("Visible") {
                let canvas = canvas_bounds(ctx, memory, g.target);
                b = if clip.is_infinite() { canvas } else { b.intersect(&canvas) };
            }
            let world = g.device().invert().map_or(b, |back| region::transformed_bounds(&b, &back));
            write_rect(memory, a.u(1), world, name.ends_with('I'));
            OK
        }
        "GdipIsClipEmpty" | "GdipIsVisibleClipEmpty" => {
            let Some(g) = graphics_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let clip = g.clip();
            let empty = if name == "GdipIsClipEmpty" {
                clip.is_empty()
            } else {
                let canvas = canvas_bounds(ctx, memory, g.target);
                canvas.is_empty() || (!clip.is_infinite() && clip.mask(&IDENTITY, region::rect_bounds(canvas)).is_empty())
            };
            put_bool(memory, a.u(1), empty)
        }
        "GdipIsVisiblePoint" | "GdipIsVisiblePointI" => {
            let Some(g) = graphics_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let p = if int { (a.i(1) as f32, a.i(2) as f32) } else { (a.f(1), a.f(2)) };
            let d = g.device().apply(p);
            let canvas = canvas_bounds(ctx, memory, g.target);
            let inside = d.0 >= canvas.x && d.0 < canvas.right() && d.1 >= canvas.y && d.1 < canvas.bottom() && g.clip().contains(d);
            put_bool(memory, a.u(3), inside)
        }
        "GdipIsVisibleRect" | "GdipIsVisibleRectI" => {
            let Some(g) = graphics_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let r = if int { RectF::new(a.i(1) as f32, a.i(2) as f32, a.i(3) as f32, a.i(4) as f32) } else { RectF::new(a.f(1), a.f(2), a.f(3), a.f(4)) };
            let d = region::transformed_bounds(&r, &g.device());
            let canvas = canvas_bounds(ctx, memory, g.target);
            let area = d.intersect(&canvas);
            let visible = !area.is_empty() && (g.clip().is_infinite() || !Region::Rect(area).combine(region::INTERSECT, g.clip()).map_or(true, |r| r.is_empty()));
            put_bool(memory, a.u(5), visible)
        }
        "GdipGraphicsClear" => {
            let Some(g) = graphics_of(ctx, h) else { return Some(INVALID_PARAMETER) };
            let color = a.u(1);
            if let Some(s) = record_on(ctx, &g, |rec| rec.clear(color)) {
                return Some(s);
            }
            let r = Render::of(&g);
            on_canvas(ctx, memory, r.target, |canvas| {
                let mut mask = Mask::full(canvas.bounds());
                if let Some(clip) = r.clip_mask(mask.bounds()) {
                    mask = mask.clipped(&clip);
                }
                paint_mask(canvas, &mask, &Brush::Solid(color), &IDENTITY, true, (0, 0));
            })
        }
        "GdipGetNearestColor" => OK,
        _ => return None,
    })
}

/// Combine a region (world units, or device units with `world` false)
/// into a graphics' clip.
fn set_clip(ctx: &ApiContext, h: u32, mut region: Region, world: bool, mode: u32) -> u32 {
    let Some(g) = graphics_of(ctx, h) else { return INVALID_PARAMETER };
    if world {
        region.transform(&g.device());
    }
    match g.state.clip.clone().combine(mode, region) {
        Some(clip) => edit_graphics(ctx, h, |g| g.state.clip = clip),
        None => INVALID_PARAMETER,
    }
}
