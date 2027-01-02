//! The standard system icons (`LoadIcon(NULL, IDI_*)`, `LoadImage(NULL,
//! IDI_*, IMAGE_ICON, ...)`, `LoadIconMetric`, `LoadIconWithScaleDown`,
//! `SHGetStockIconInfo`, `SHDefExtractIcon`): smooth 32-bit straight-alpha
//! planes rendered at the asked or metric size, with a 1-bit mask that is
//! 1 only where alpha is 0 (#2934; measured in
//! `scripts/windows-oracle/icon2934.c`, run 53287072058).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, HashSet};

use super::icon_planes::{
    remember_icon_origin, remember_icon_planes, remember_small_icon_planes, IconOrigin, IconPlanes,
};
use crate::win32::{
    icon::{Icon, IconImage, ICON_LARGEST},
    ApiContext,
};

/// Whether `id` is one of `IDI_APPLICATION` (32512) .. `IDI_SHIELD` (32518).
pub fn is_system_id(id: u32) -> bool {
    (32512..=32518).contains(&id)
}

/// Shared handles handed out by `LoadIcon(0, IDI_*)` and `LoadImage(0,
/// IDI_*, IMAGE_ICON, ..., LR_SHARED)`: reused across calls and kept alive
/// across `DestroyIcon` (`icon2934.c`).
#[derive(Default)]
struct SharedSystemIcons {
    by_key: HashMap<(u32, i32, i32), u32>,
    handles: HashSet<u32>,
}

/// Whether `handle` is a shared system icon handle (`DestroyIcon` leaves
/// it alive).
pub fn is_shared(ctx: &ApiContext, handle: u32) -> bool {
    ctx.shared
        .borrow()
        .ext
        .find::<SharedSystemIcons>()
        .is_some_and(|s| s.handles.contains(&handle))
}

/// `GetIconInfoEx`'s origin of standard icon `id`: `wResID = id`,
/// `szModName = "USER32"`.
pub fn origin(id: u32) -> IconOrigin {
    IconOrigin {
        id: id as u16,
        module: "USER32".encode_utf16().collect(),
        name: Vec::new(),
    }
}

/// `IconImage` (`gui.icons`) from 32-bit `planes`: pixels at least half
/// opaque keep their RGB colour.
pub fn image_of(planes: &IconPlanes) -> IconImage {
    let pixels = planes
        .image
        .iter()
        .map(|&p| (p >> 24 >= 0x80).then_some(p & 0xFF_FFFF))
        .collect();
    IconImage {
        width: planes.width,
        height: planes.height,
        pixels,
    }
}

/// Allocate (or reuse when `shared`) an icon handle for standard icon `id`
/// of `(width, height)` with small image `small_side` square.
pub fn handle(
    ctx: &ApiContext,
    id: u32,
    (width, height): (i32, i32),
    small_side: i32,
    shared: bool,
    with_origin: bool,
) -> Option<u32> {
    if !is_system_id(id)
        || !(1..=ICON_LARGEST).contains(&width)
        || !(1..=ICON_LARGEST).contains(&height)
    {
        return None;
    }
    if shared {
        if let Some(&existing) = ctx
            .shared
            .borrow()
            .ext
            .find::<SharedSystemIcons>()
            .and_then(|s| s.by_key.get(&(id, width, height)))
        {
            return Some(existing);
        }
    }
    let small_side = small_side.clamp(1, ICON_LARGEST);
    let large_planes = planes(id, width, height)?;
    let small_planes = if (width, height) == (small_side, small_side) {
        large_planes.clone()
    } else {
        planes(id, small_side, small_side)?
    };
    let icon = Icon {
        large: image_of(&large_planes),
        small: image_of(&small_planes),
    };
    let made = {
        let mut state = ctx.shared.borrow_mut();
        let made = state.alloc_user_handle();
        state.gui.icons.insert(made, icon);
        if shared {
            let cache = state.ext.get_mut::<SharedSystemIcons>();
            cache.by_key.insert((id, width, height), made);
            cache.handles.insert(made);
        }
        made
    };
    remember_icon_planes(ctx, made, large_planes);
    if (width, height) != (small_side, small_side) {
        remember_small_icon_planes(ctx, made, small_planes);
    }
    if with_origin {
        remember_icon_origin(ctx, made, origin(id));
    }
    Some(made)
}

/// Smooth 32-bit straight-alpha planes of standard icon `id` at
/// `width` x `height`, anti-aliased on a 4 x 4 subpixel grid.
pub fn planes(id: u32, width: i32, height: i32) -> Option<IconPlanes> {
    if !is_system_id(id)
        || !(1..=ICON_LARGEST).contains(&width)
        || !(1..=ICON_LARGEST).contains(&height)
    {
        return None;
    }
    let (w, h) = (width as usize, height as usize);
    let mut and = Vec::with_capacity(w * h);
    let mut image = Vec::with_capacity(w * h);
    for py in 0..height {
        for px in 0..width {
            let (mut cov, mut sr, mut sg, mut sb) = (0u32, 0u32, 0u32, 0u32);
            for sy in 0..4i64 {
                let v = ((8 * py as i64 + 2 * sy + 1) * 1000) / (4 * height as i64) - 1000;
                for sx in 0..4i64 {
                    let u = ((8 * px as i64 + 2 * sx + 1) * 1000) / (4 * width as i64) - 1000;
                    if let Some(rgb) = sample(id, u, v) {
                        cov += 1;
                        sr += (rgb >> 16) & 0xFF;
                        sg += (rgb >> 8) & 0xFF;
                        sb += rgb & 0xFF;
                    }
                }
            }
            if cov == 0 {
                and.push(true);
                image.push(0);
            } else {
                let a = (cov * 255 + 8) / 16;
                let r = (sr + cov / 2) / cov;
                let g = (sg + cov / 2) / cov;
                let b = (sb + cov / 2) / cov;
                and.push(false);
                image.push(a << 24 | r << 16 | g << 8 | b);
            }
        }
    }
    Some(IconPlanes {
        width,
        height,
        and,
        image,
        alpha: true,
        premultiplied: false,
        mono: false,
        hot: None,
    })
}

/// Squared distance from `p` to segment `a`..`b` in `[-1000, 1000]` units.
fn dist_sq_seg((px, py): (i64, i64), (ax, ay): (i64, i64), (bx, by): (i64, i64)) -> i64 {
    let (vx, vy) = (bx - ax, by - ay);
    let (wx, wy) = (px - ax, py - ay);
    let len_sq = vx * vx + vy * vy;
    if len_sq == 0 {
        return wx * wx + wy * wy;
    }
    let dot = (wx * vx + wy * vy).clamp(0, len_sq);
    let dx = px as i128 * len_sq as i128 - (ax * len_sq + vx * dot) as i128;
    let dy = py as i128 * len_sq as i128 - (ay * len_sq + vy * dot) as i128;
    let d = len_sq as i128;
    ((dx * dx + dy * dy) / (d * d)) as i64
}

fn in_rounded_box(u: i64, v: i64, hw: i64, hh: i64, r: i64) -> bool {
    if u.abs() > hw || v.abs() > hh {
        return false;
    }
    let (qx, qy) = ((u.abs() - (hw - r)).max(0), (v.abs() - (hh - r)).max(0));
    qx * qx + qy * qy <= r * r
}

fn in_triangle_rounded(u: i64, v: i64, top_y: i64, base_x: i64, base_y: i64, r: i64) -> bool {
    let h = base_y - top_y;
    if v >= top_y && v <= base_y && h * u.abs() <= base_x * (v - top_y) {
        return true;
    }
    let (a, b, c) = ((0, top_y), (-base_x, base_y), (base_x, base_y));
    let d2 = dist_sq_seg((u, v), a, b)
        .min(dist_sq_seg((u, v), b, c))
        .min(dist_sq_seg((u, v), c, a));
    d2 <= r * r
}

fn in_shield(u: i64, v: i64, top: i64, bot: i64, hw_top: i64) -> bool {
    let arch = top + (u * u) / 7000;
    if v < arch || v > bot {
        return false;
    }
    if v <= -120 {
        return u.abs() <= hw_top;
    }
    let span = bot + 120;
    let t = v + 120;
    let hw = hw_top * (span * span - t * t) / (span * span);
    u.abs() <= hw
}

/// Colour at normalized point `(u, v)` in `[-1000, 1000]^2` (`None` clear).
fn sample(id: u32, u: i64, v: i64) -> Option<u32> {
    let r2 = u * u + v * v;
    match id {
        // IDI_APPLICATION / IDI_WINLOGO: rounded window with blue caption.
        32512 | 32517 => {
            if !in_rounded_box(u, v, 830, 750, 180) {
                return None;
            }
            if !in_rounded_box(u, v, 715, 635, 90) {
                return Some(0x2568F5);
            }
            if v < -290 {
                let d2 = (u + 480) * (u + 480) + (v + 465) * (v + 465);
                return Some(if d2 <= 65 * 65 { 0xFFFFFF } else { 0x3B82F6 });
            }
            Some(if v < -220 { 0x2568F5 } else { 0xFFFFFF })
        }
        // IDI_HAND / IDI_ERROR: red circle with white cross.
        32513 => {
            if r2 > 860 * 860 {
                return None;
            }
            if r2 > 740 * 740 {
                return Some(0xF42828);
            }
            let cross = dist_sq_seg((u, v), (-340, -340), (340, 340)) <= 105 * 105
                || dist_sq_seg((u, v), (-340, 340), (340, -340)) <= 105 * 105;
            Some(if cross { 0xFFFFFF } else { 0xDC2626 })
        }
        // IDI_QUESTION: white circular bubble with azure rim and blue '?'.
        32514 => {
            if r2 > 860 * 860 {
                return None;
            }
            if r2 > 740 * 740 {
                return Some(0x1D6BF3);
            }
            let hr2 = u * u + (v + 240) * (v + 240);
            let hook = (105 * 105..=285 * 285).contains(&hr2) && !(u < -30 && v > -200)
                || (u + 195) * (u + 195) + (v + 240) * (v + 240) <= 90 * 90;
            let stem = dist_sq_seg((u, v), (185, -170), (0, 20)) <= 90 * 90
                || dist_sq_seg((u, v), (0, 20), (0, 175)) <= 90 * 90;
            let dot = u * u + (v - 425) * (v - 425) <= 105 * 105;
            Some(if hook || stem || dot { 0x1557C0 } else { 0xFFFFFF })
        }
        // IDI_EXCLAMATION / IDI_WARNING: rounded gold triangle with '!'.
        32515 => {
            if !in_triangle_rounded(u, v, -650, 630, 530, 165) {
                return None;
            }
            if !in_triangle_rounded(u, v, -545, 535, 455, 65) {
                return Some(0xF49D0C);
            }
            let mark = dist_sq_seg((u, v), (0, -330), (0, 140)) <= 85 * 85
                || u * u + (v - 375) * (v - 375) <= 95 * 95;
            Some(if mark { 0x1E1E1E } else { 0xFACC15 })
        }
        // IDI_ASTERISK / IDI_INFORMATION: white circular bubble with blue 'i'.
        32516 => {
            if r2 > 860 * 860 {
                return None;
            }
            if r2 > 740 * 740 {
                return Some(0x1D6BF3);
            }
            let glyph = u * u + (v + 380) * (v + 380) <= 105 * 105
                || dist_sq_seg((u, v), (0, -110), (0, 420)) <= 95 * 95;
            Some(if glyph { 0x1557C0 } else { 0xFFFFFF })
        }
        // IDI_SHIELD: quartered blue and gold shield.
        32518 => {
            if !in_shield(u, v, -800, 840, 740) {
                return None;
            }
            if !in_shield(u, v, -680, 710, 620) {
                return Some(0x1E6BF3);
            }
            Some(if (u < 0) == (v < 0) { 0x2563EB } else { 0xFACC15 })
        }
        _ => None,
    }
}
