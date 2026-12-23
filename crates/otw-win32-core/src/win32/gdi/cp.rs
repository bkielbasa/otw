//! Where TA_UPDATECP leaves the current position after TextOut and
//! ExtTextOut (#1388, #1438), as measured on Windows Server 2025 and 2022
//! (scripts/windows-oracle/cell1360.c, run 51061627445, and its round
//! 1388, run 51147705071; usp1289.c rounds 1393b and 1393c, runs
//! 51133510349 and 51135185449).
//!
//! GDI does not add the text's logical width to the position. It takes
//! the position to the device exactly, moves it there by the run's device
//! advance (each glyph's device advance; lpDx's sum scaled exactly, not
//! in `dx_places`' sixteenths: at 2/3 from 1 lpDx 2 ends at 3), floors
//! that to its pixel and takes the pixel back to logical units:
//!
//! - TA_LEFT moves it by the advance in the direction the run goes on the
//!   device, TA_RIGHT the other way, TA_CENTER not at all (the start's own
//!   pixel taken back: from 1 at a scale of 3/2 it is 0).
//! - The run goes right on the device in GM_COMPATIBLE (left on a mirrored
//!   DC), in GM_ADVANCED the way the world transform and mapping take
//!   logical x (right on a mirrored DC too, #1390). So on a mapping of -1
//!   by 1 TA_LEFT's "f" moves it to -3, on a mirrored DC in GM_ADVANCED a
//!   space to -5.
//! - Back to logical: the device x divided by the scale held as a binary
//!   fraction of 32 significant bits, rounded to the nearest (halves away
//!   from zero), plus the device origin's own place taken back the same
//!   way and rounded (halves up). A world transform's move is a whole
//!   pixel first, halves up (0.75 is 1). At 3/2 from viewport origin 400,
//!   a run 49 long ends at 48; under a world scale of 1.5 " f" (16 device
//!   pixels) moves it 10, under -2 "Wf" (43) 21.
//! - ETO_PDY's rises move it up by their sum. Where nothing flips, by the
//!   sum whatever the alignment; where the mapping, the world transform
//!   or a mirrored DC flips x or y, the rise goes with the run: TA_RIGHT
//!   the other way, TA_CENTER not at all, on a mirrored DC TA_LEFT as
//!   TA_RIGHT. Up is the glyphs' up: the device's, but down it where
//!   GM_ADVANCED draws them upside down (a world transform of 1 by -1;
//!   not MM_LOMETRIC). The y is taken back as the x is.
//! - An empty string leaves the position where it was.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::DcAttrs;

/// How far the text runs along x.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Along {
    /// The device pixels its glyphs advance (no lpDx).
    Device(i32),
    /// The device length in sixteenths of a pixel: glyphs with
    /// SetTextCharacterExtra's extra after each, exactly (#1512).
    Sixteenths(i64),
    /// lpDx's sum, logical units.
    Logical(i32),
}

/// One axis of the DC's map from logical to device units when it neither
/// turns nor shears: device = (num * logical + off) / den, `den` > 0.
#[derive(Clone, Copy, Debug)]
struct Axis {
    num: i128,
    off: i128,
    den: i128,
}

/// `v` as n / 2^e (a float's exact value).
fn dyadic(v: f64) -> Option<(i128, u32)> {
    if !v.is_finite() {
        return None;
    }
    let mut e = 0u32;
    let mut m = v;
    while m.fract() != 0.0 {
        if e >= 40 {
            return None;
        }
        m *= 2.0;
        e += 1;
    }
    (m.abs() < 1e12).then_some((m as i128, e))
}

fn floor_div(p: i128, q: i128) -> i128 {
    let (p, q) = if q < 0 { (-p, -q) } else { (p, q) };
    p.div_euclid(q)
}

/// p / q to the nearest whole number, halves up.
fn half_up(p: i128, q: i128) -> i128 {
    let (p, q) = if q < 0 { (-p, -q) } else { (p, q) };
    (2 * p + q).div_euclid(2 * q)
}

/// p / q to the nearest whole number, halves away from zero.
fn half_away(p: i128, q: i128) -> i128 {
    let (p, q) = if q < 0 { (-p, -q) } else { (p, q) };
    if p < 0 {
        -half_up(-p, q)
    } else {
        half_up(p, q)
    }
}

impl Axis {
    /// The axis of the DC: world scale `m` and move `t` (the move a whole
    /// pixel, halves up), the mapping's origins and extents.
    fn new(m: f32, t: f32, (wo, wext): (i32, i32), (vo, vext): (i32, i32), text: bool) -> Option<Axis> {
        let (mn, e) = dyadic(f64::from(m))?;
        let t = i128::from((f64::from(t) + 0.5).floor() as i32);
        let (w, v) = if text { (1, 1) } else { (i128::from(if wext == 0 { 1 } else { wext }), i128::from(vext)) };
        let scale = 1i128 << e;
        let (mut num, mut off, mut den) = (mn * v, (t - i128::from(wo)) * scale * v + i128::from(vo) * scale * w, scale * w);
        if den < 0 {
            (num, off, den) = (-num, -off, -den);
        }
        (num != 0).then_some(Axis { num, off, den })
    }

    /// The device place of logical `l` plus `extra` device units (`extra`
    /// over `extra_den`), floored to its pixel.
    fn floored(&self, l: i32, extra: i128, extra_den: i128) -> Option<i128> {
        let at = self.num.checked_mul(i128::from(l))?.checked_add(self.off)?.checked_mul(extra_den)?;
        Some(floor_div(at.checked_add(extra.checked_mul(self.den)?)?, self.den.checked_mul(extra_den)?))
    }

    /// Device `d` back to logical units: over the scale held as a binary
    /// fraction of 32 significant bits (halves away from zero), plus the
    /// origin's place taken back so (halves up).
    fn back(&self, d: i128) -> Option<i32> {
        let (n, den) = (self.num.abs(), self.den);
        let bits = |v: i128| 128 - v.leading_zeros() as i32;
        let mut e = bits(n) - bits(den);
        let below = if e >= 0 { n < den << e } else { n << -e < den };
        if below {
            e -= 1;
        }
        let k = 31 - e;
        if !(0..=60).contains(&k) {
            return None;
        }
        let shl = |v: i128| v.checked_mul(1i128 << k);
        let m = (shl(n)?.checked_mul(2)? + den).div_euclid(2 * den) * self.num.signum();
        let along = half_away(shl(d)?, m);
        let origin = half_up(-shl(self.off)?, self.den.checked_mul(m)?);
        i32::try_from(along + origin).ok()
    }

    /// Device units a logical length is, exactly: (value, over).
    fn length(&self, l: i32) -> (i128, i128) {
        (self.num.abs() * i128::from(l), self.den)
    }
}

/// The DC's x and y axes, or None where its transform turns or shears.
fn axes(attrs: &DcAttrs) -> Option<(Axis, Axis)> {
    let w = attrs.world;
    if w[1] != 0.0 || w[2] != 0.0 {
        return None;
    }
    let text = attrs.map_mode == 1;
    let mut x = Axis::new(w[0], w[4], (attrs.window_org.0, attrs.window_ext.0), (attrs.viewport_org.0, attrs.viewport_ext.0), text)?;
    let y = Axis::new(w[3], w[5], (attrs.window_org.1, attrs.window_ext.1), (attrs.viewport_org.1, attrs.viewport_ext.1), text)?;
    if attrs.mirrored() {
        x = Axis { num: -x.num, off: i128::from(attrs.layout_width - 1) * x.den - x.off, den: x.den };
    }
    Some((x, y))
}

/// Where TA_UPDATECP leaves the position after text drawn from it (the
/// DC's own, `attrs.pos`) by its alignment: `along` x, ETO_PDY's `rise`
/// (the sum of its dy). None where the DC turns or shears (the caller's
/// own answer then).
pub fn after_text(attrs: &DcAttrs, along: Along, rise: i32) -> Option<(i32, i32)> {
    let (x, y) = axes(attrs)?;
    let mirrored = attrs.mirrored();
    let a: i128 = match attrs.text_align & 6 {
        0 => 1,
        2 => -1,
        _ => 0,
    };
    // The way the run goes on the device.
    let dir = if !attrs.advanced {
        if mirrored { -1 } else { 1 }
    } else if mirrored {
        -x.num.signum()
    } else {
        x.num.signum()
    };
    let (len, over) = match along {
        Along::Device(w) => (i128::from(w), 1),
        Along::Sixteenths(s) => (i128::from(s), 16),
        Along::Logical(s) => x.length(s),
    };
    let (lx, ly) = attrs.pos;
    let px = x.back(x.floored(lx, a * dir * len, over)?)?;
    if rise == 0 {
        return Some((px, ly));
    }
    let flips = mirrored || x.num < 0 || y.num < 0;
    let ay = if !flips {
        1
    } else if mirrored {
        -a
    } else {
        a
    };
    // Up the device, but down it where GM_ADVANCED draws the glyphs
    // upside down (a world transform or an isotropic or anisotropic
    // mapping flipping y, `ttfont::device_flip`; MM_LOMETRIC's does not).
    let set = matches!(attrs.map_mode, 7 | 8);
    let upside_down = attrs.advanced && ((attrs.world[3] < 0.0) != (set && (attrs.window_ext.1 < 0) != (attrs.viewport_ext.1 < 0)));
    let up = if upside_down { y.num.abs() } else { -y.num.abs() };
    let py = y.back(y.floored(ly, ay * up * i128::from(rise), y.den)?)?;
    Some((px, py))
}

/// Where GDI leaves the position after text from logical x 0 to `end`
/// with lpDx (TA_LEFT, the DC's own alignment aside): [`after_text`]'s x.
/// Uniscribe asks GDI this to place a raster font's items (#1393).
pub fn updated_cp_x(attrs: &DcAttrs, end: i32) -> Option<i32> {
    let attrs = DcAttrs { pos: (0, attrs.pos.1), text_align: 0, ..attrs.clone() };
    after_text(&attrs, Along::Logical(end), 0).map(|p| p.0)
}

/// [`after_text`] for TrueType glyphs laid out by `ttfont::layout_linked`
/// on the DC: their device advances (each a whole pixel of the font made
/// for the device, taken along the DC's x) or lpDx's (ETO_PDY's pairs
/// when `pdy`). None for a turned font (its own answer then).
pub fn truetype_end(attrs: &DcAttrs, fonts: &[crate::win32::ttfont::Font], glyphs: &[crate::win32::ttfont::LinkedGlyph], dx: Option<&[i32]>, pdy: bool) -> Option<(i32, i32)> {
    if fonts.first()?.angle != 0.0 || glyphs.is_empty() {
        return None;
    }
    let (along, rise) = match dx {
        Some(dx) if pdy => (Along::Logical(dx.iter().step_by(2).sum()), dx.iter().skip(1).step_by(2).sum()),
        Some(dx) => (Along::Logical(dx.iter().sum()), 0),
        None => (Along::Sixteenths(truetype_sixteenths(attrs, fonts, glyphs)), 0),
    };
    after_text(attrs, along, rise)
}

/// The device length of TrueType glyphs laid out on the DC without lpDx,
/// in sixteenths of a pixel along its x: each glyph's device advance (a
/// whole pixel of the font made for the device) and SetTextCharacterExtra's
/// extra after it in sixteenths (the nearest). Measured (cell1360.c
/// rounds 1502 and 1512, #1512): DejaVu Sans' "Hello" (17 pixels) with an
/// extra of 5 on MM_LOMETRIC is 26.375 pixels, TA_UPDATECP's position 69
/// (426), its OPAQUE cell 27.
pub fn truetype_sixteenths(attrs: &DcAttrs, fonts: &[crate::win32::ttfont::Font], glyphs: &[crate::win32::ttfont::LinkedGlyph]) -> i64 {
    truetype_steps(attrs, fonts, glyphs).iter().map(|s| s.0).sum()
}

/// Each visible glyph's step (`truetype_sixteenths`) and its own device
/// advance, in sixteenths of a pixel: the advance alone where the extra
/// leaves it nothing or less, as `gdi::extent_steps` (round 1512b:
/// DejaVu Sans' "Hi" with an extra of -6 moves the position 9 pixels,
/// its 'i' its own 4).
pub fn truetype_steps(attrs: &DcAttrs, fonts: &[crate::win32::ttfont::Font], glyphs: &[crate::win32::ttfont::LinkedGlyph]) -> Vec<(i64, i64)> {
    let along_x = f64::from(crate::win32::gdipath::linear(attrs)[0]).abs();
    let extra = extra_sixteenths(attrs);
    glyphs
        .iter()
        .filter(|g| g.visible)
        .map(|g| {
            let font = &fonts[g.font];
            let device = f64::from(font.device_sixteenths(g.glyph)) / 16.0 / f64::from(font.across) * along_x;
            let advance = 16 * device.round() as i64;
            (if advance + extra > 0 { advance + extra } else { advance }, advance)
        })
        .collect()
}

/// How far right of its start TrueType glyphs without lpDx fill their
/// OPAQUE cell, in whole pixels: to the pixel their exact length or a
/// glyph's black box from its place (its A and B), whichever is further,
/// ends in (round 1512b: DejaVu Sans' "Hi" with an extra of -6 unscaled,
/// 9 pixels long, fills 11, its 'H' (black to 11) at 0; on MM_LOMETRIC
/// "Hi" with -2, 5.5 long, 7, its 'i' at 4.25. A raster face's black box
/// is its advance: `gdi::text::run_reach`).
pub fn truetype_reach(attrs: &DcAttrs, fonts: &[crate::win32::ttfont::Font], glyphs: &[crate::win32::ttfont::LinkedGlyph]) -> i32 {
    let along_x = f64::from(crate::win32::gdipath::linear(attrs)[0]).abs();
    let blacks = glyphs.iter().filter(|g| g.visible).map(|g| {
        let font = &fonts[g.font];
        let m = font.glyph_metrics(g.glyph, None, false);
        let right = f64::from(m.origin.0 + m.black.0 as i32) / f64::from(font.across) * along_x;
        (16.0 * right).round() as i64
    });
    let (mut place, mut reach) = (0i64, 0i64);
    for ((step, _), black) in truetype_steps(attrs, fonts, glyphs).into_iter().zip(blacks) {
        reach = reach.max(place + black);
        place += step;
        reach = reach.max(place);
    }
    (reach + 15).div_euclid(16) as i32
}

/// SetTextCharacterExtra's extra after one character on the DC's device
/// along x, in sixteenths of a pixel (the nearest).
pub fn extra_sixteenths(attrs: &DcAttrs) -> i64 {
    let along_x = f64::from(crate::win32::gdipath::linear(attrs)[0]).abs();
    (f64::from(attrs.char_extra) * along_x * 16.0).round() as i64
}
