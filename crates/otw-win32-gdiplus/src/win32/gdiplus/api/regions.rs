//! Regions: combined, transformed, tested and read as data or rectangles.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Regions ──────────────────────────────────────────────────────────────

fn edit_region(ctx: &ApiContext, h: u32, change: impl FnOnce(&mut Region) -> bool) -> u32 {
    edit(ctx, h, |o| match o {
        Object::Region(r) => change(r).then_some(OK),
        _ => None,
    })
}

pub(super) fn regions(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args, int: bool) -> Option<u32> {
    let h = a.u(0);
    let new_region = |memory: &mut dyn GuestMemory, out: u32, r: Region| {
        let handle = add(ctx, Object::Region(r));
        write_handle(memory, out, handle)
    };
    let combine = |r: &mut Region, mode: u32, other: Region| match r.clone().combine(mode, other) {
        Some(c) => {
            *r = c;
            true
        }
        None => false,
    };
    Some(match name {
        "GdipCreateRegion" => new_region(memory, a.u(0), Region::Infinite),
        "GdipCreateRegionRect" | "GdipCreateRegionRectI" => {
            let r = read_rect(memory, a.u(0), int);
            new_region(memory, a.u(1), Region::Rect(r))
        }
        "GdipCreateRegionPath" => match path_of(ctx, a.u(0)) {
            Some(p) => new_region(memory, a.u(1), Region::Path(p)),
            None => INVALID_PARAMETER,
        },
        "GdipCreateRegionHrgn" => {
            let rects = match ctx.shared.borrow().gdi.objects.get(&a.u(0)) {
                Some(crate::win32::gdi::GdiObject::Region(r)) => r.rects.clone(),
                _ => return Some(INVALID_PARAMETER),
            };
            let mut region = Region::Empty;
            for r in rects {
                region = region.combine(region::UNION, Region::Rect(RectF::new(r.left as f32, r.top as f32, r.width() as f32, r.height() as f32))).unwrap_or(Region::Empty);
            }
            new_region(memory, a.u(1), region)
        }
        "GdipCloneRegion" => match region_of(ctx, h) {
            Some(r) => new_region(memory, a.u(1), r),
            None => INVALID_PARAMETER,
        },
        "GdipDeleteRegion" => status(matches!(remove(ctx, h), Some(Object::Region(_)))),
        "GdipSetInfinite" => edit_region(ctx, h, |r| {
            *r = Region::Infinite;
            true
        }),
        "GdipSetEmpty" => edit_region(ctx, h, |r| {
            *r = Region::Empty;
            true
        }),
        "GdipCombineRegionRect" | "GdipCombineRegionRectI" => {
            let rect = read_rect(memory, a.u(1), int);
            edit_region(ctx, h, |r| combine(r, a.u(2), Region::Rect(rect)))
        }
        "GdipCombineRegionPath" => match path_of(ctx, a.u(1)) {
            Some(p) => edit_region(ctx, h, |r| combine(r, a.u(2), Region::Path(p))),
            None => INVALID_PARAMETER,
        },
        "GdipCombineRegionRegion" => match region_of(ctx, a.u(1)) {
            Some(other) => edit_region(ctx, h, |r| combine(r, a.u(2), other)),
            None => INVALID_PARAMETER,
        },
        "GdipTranslateRegion" | "GdipTranslateRegionI" => {
            let (dx, dy) = if int { (a.i(1) as f32, a.i(2) as f32) } else { (a.f(1), a.f(2)) };
            edit_region(ctx, h, |r| {
                r.translate(dx, dy);
                true
            })
        }
        "GdipTransformRegion" => match matrix_of(ctx, a.u(1)) {
            Some(m) => edit_region(ctx, h, |r| {
                r.transform(&m);
                true
            }),
            None => INVALID_PARAMETER,
        },
        // (region, graphics, &rect)
        "GdipGetRegionBounds" | "GdipGetRegionBoundsI" => match region_of(ctx, h) {
            Some(r) => {
                write_rect(memory, a.u(2), r.bounds(), int);
                OK
            }
            None => INVALID_PARAMETER,
        },
        // (region, graphics, &HRGN)
        "GdipGetRegionHRgn" => match region_of(ctx, h) {
            Some(r) => {
                if r.is_infinite() {
                    let _ = memory.write_ptr(a.u(2), 0);
                    return Some(OK);
                }
                let m = graphics_of(ctx, a.u(1)).map_or(IDENTITY, |g| g.device());
                let rects = r.scans(&m).into_iter().map(|(l, t, rr, b)| gfx::Rect::new(l, t, rr, b)).collect();
                let handle = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Region(gfx::Region { rects }));
                let _ = memory.write_ptr(a.u(2), handle as u64);
                OK
            }
            None => INVALID_PARAMETER,
        },
        "GdipIsEmptyRegion" | "GdipIsInfiniteRegion" => match region_of(ctx, h) {
            Some(r) => put_bool(memory, a.u(2), if name == "GdipIsEmptyRegion" { r.is_empty() } else { r.is_infinite() }),
            None => INVALID_PARAMETER,
        },
        // (region, other, graphics, &result)
        "GdipIsEqualRegion" => match (region_of(ctx, h), region_of(ctx, a.u(1))) {
            (Some(x), Some(y)) => {
                let equal = if x.is_infinite() || y.is_infinite() {
                    x.is_infinite() && y.is_infinite()
                } else {
                    // Compared as masks of at most EQUAL_REGION_AREA
                    // pixels: big regions are scaled down (their bounds
                    // were up to 8 Mi pixels a side, 64 TiB of mask, #352).
                    let (m, bounds) = region::sampled(x.bounds().union(&y.bounds()), EQUAL_REGION_AREA);
                    let (mx, my) = (x.mask(&m, bounds), y.mask(&m, bounds));
                    mx.combine(&my, bounds, |p, q| u8::from((p >= 128) != (q >= 128))).cov.iter().all(|&c| c == 0)
                };
                put_bool(memory, a.u(3), equal)
            }
            _ => INVALID_PARAMETER,
        },
        // (region, x, y, graphics, &result)
        "GdipIsVisibleRegionPoint" | "GdipIsVisibleRegionPointI" => match region_of(ctx, h) {
            Some(r) => {
                let p = if int { (a.i(1) as f32, a.i(2) as f32) } else { (a.f(1), a.f(2)) };
                put_bool(memory, a.u(4), r.contains(p))
            }
            None => INVALID_PARAMETER,
        },
        // (region, x, y, w, h, graphics, &result)
        "GdipIsVisibleRegionRect" | "GdipIsVisibleRegionRectI" => match region_of(ctx, h) {
            Some(r) => {
                let rect = if int { RectF::new(a.i(1) as f32, a.i(2) as f32, a.i(3) as f32, a.i(4) as f32) } else { RectF::new(a.f(1), a.f(2), a.f(3), a.f(4)) };
                let hit = r.combine(region::INTERSECT, Region::Rect(rect)).is_some_and(|x| !x.is_empty());
                put_bool(memory, a.u(6), hit)
            }
            None => INVALID_PARAMETER,
        },
        // (region, &count, matrix)
        "GdipGetRegionScansCount" => match region_of(ctx, h) {
            Some(r) => {
                let m = matrix_of(ctx, a.u(2)).unwrap_or(IDENTITY);
                write_u32(memory, a.u(1), r.scans(&m).len() as u32);
                OK
            }
            None => INVALID_PARAMETER,
        },
        // (region, rects, &count, matrix)
        "GdipGetRegionScans" | "GdipGetRegionScansI" => match region_of(ctx, h) {
            Some(r) => {
                let m = matrix_of(ctx, a.u(3)).unwrap_or(IDENTITY);
                let scans = r.scans(&m);
                for (i, &(l, t, rr, b)) in scans.iter().enumerate() {
                    write_rect(memory, a.u(1) + 16 * i as u32, RectF::new(l as f32, t as f32, (rr - l) as f32, (b - t) as f32), int);
                }
                write_u32(memory, a.u(2), scans.len() as u32);
                OK
            }
            None => INVALID_PARAMETER,
        },
        _ => return None,
    })
}
