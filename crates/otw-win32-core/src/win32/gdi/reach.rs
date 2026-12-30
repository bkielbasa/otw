//! Where on its surface a drawing call can draw, told before it draws
//! (#2997): of a DIB section only that part is read from the program's
//! bits before the call and written back after it (`dib_part`).
//!
//! A reach may be larger than what is drawn, never smaller: what a call
//! draws outside it would not get to the program's bits. The tests of OTW
//! check it for every call they make ([`drawing`]). A call that says nothing
//! may draw anywhere in the DC's clip.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The rectangle of the surface a drawing call draws nowhere outside of
/// (and reads nothing of the surface outside of).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reach {
    pub(super) rect: Rect,
    /// Every pixel of it inside the clip is written, whatever it was: what
    /// is there need not be read.
    pub(super) covers: bool,
}

impl Reach {
    /// Somewhere inside `rect` (its extents of either sign).
    pub fn inside(rect: Rect) -> Reach {
        Reach { rect: rect.normalized(), covers: false }
    }

    /// All of `rect` when `all`, else somewhere inside it.
    pub fn filling(rect: Rect, all: bool) -> Reach {
        Reach { covers: all, ..Reach::inside(rect) }
    }

    /// `by` pixels more on each side.
    pub fn wider(self, by: i32) -> Reach {
        let r = self.rect;
        Reach::inside(Rect::new(r.left.saturating_sub(by), r.top.saturating_sub(by), r.right.saturating_add(by), r.bottom.saturating_add(by)))
    }

    /// What of this one is inside `rect` (a call's own clip rectangle).
    pub fn within(self, rect: Rect) -> Reach {
        Reach::inside(self.rect.intersect(&rect.normalized()))
    }

    /// This one and `rect`.
    pub fn and(self, rect: Rect) -> Reach {
        Reach::inside(self.rect.union(&rect.normalized()))
    }
}

/// Coordinates past this (far from any surface) are not reckoned with: a
/// call with one may draw anywhere in the clip.
const FARTHEST: f64 = (1 << 20) as f64;

/// The box of `points` (of the surface), `around` more on each side. None
/// with a point too far out; nothing for no points.
pub fn around(points: impl IntoIterator<Item = (f64, f64)>, around: f64) -> Option<Reach> {
    let mut bounds: Option<(f64, f64, f64, f64)> = None;
    for (x, y) in points {
        // (A NaN is not inside either.)
        if !(x.abs() <= FARTHEST && y.abs() <= FARTHEST) {
            return None;
        }
        bounds = Some(bounds.map_or((x, y, x, y), |(l, t, r, b)| (l.min(x), t.min(y), r.max(x), b.max(y))));
    }
    let Some((l, t, r, b)) = bounds else { return Some(Reach::inside(Rect::default())) };
    if !(0.0..=FARTHEST).contains(&around) {
        return None;
    }
    let low = |v: f64| (v - around).floor() as i32;
    let high = |v: f64| (v + around).ceil() as i32 + 1;
    Some(Reach::inside(Rect::new(low(l), low(t), high(r), high(b))))
}

/// What the ways a point is rounded, a mirrored DC's pixel and the edges
/// some shapes keep come to, in pixels.
const ROUNDING: f64 = 2.0;

impl DrawCtx {
    /// A logical point on the surface, not rounded (NaN: too far out for
    /// the single precision `pt` works in to be near it).
    fn exact(&self, (x, y): (i32, i32)) -> (f64, f64) {
        let w = &self.attrs.world;
        let (fx, fy) = (f64::from(x), f64::from(y));
        if *w != IDENTITY {
            let terms = [fx, fy, fx * f64::from(w[0]), fy * f64::from(w[2]), f64::from(w[4]), fx * f64::from(w[1]), fy * f64::from(w[3]), f64::from(w[5])];
            if !terms.iter().all(|v| v.abs() <= FARTHEST) {
                return (f64::NAN, f64::NAN);
            }
        }
        let (dx, dy) = self.attrs.lp_to_dp_exact(x, y);
        (self.attrs.mirror_xf(dx) + f64::from(self.origin.0), dy + f64::from(self.origin.1))
    }

    /// How far from its line the DC's pen reaches: half its width, more
    /// where a square cap or a mitre sticks out.
    fn pen_around(&self) -> f64 {
        let pen = &self.pen;
        if pen.null || !pen.region {
            return f64::from(self.stroke.width.max(1));
        }
        let skew = pen.skew.map_or(0.0, |(u, v)| u.0.abs() + u.1.abs() + v.0.abs() + v.1.abs());
        let half = f64::from(pen.width.max(pen.nib.0.abs()).max(pen.nib.1.abs())).max(f64::from(pen.radius.0.abs().max(pen.radius.1.abs())) / 8.0) / 2.0;
        // (A mitre's length is counted over the pen's whole width; a
        // rectangle's right corners stick out by less than a square cap.)
        let out = if pen.join == gdipen::PS_JOIN_MITER { f64::from(pen.miter).max(2.0) } else { 2.0 };
        (half.max(skew) + 1.0) * out
    }

    /// Lines, curves and polygons through logical `points` (a curve lies
    /// inside its control points) with the pen and the brush.
    pub fn lines_reach(&self, points: impl IntoIterator<Item = (i32, i32)>) -> Option<Reach> {
        around(points.into_iter().map(|p| self.exact(p)), self.pen_around() + ROUNDING)
    }

    /// A path's `points` (device units, from the DC's origin), stroked and
    /// filled.
    pub fn path_reach(&self, points: impl IntoIterator<Item = (f32, f32)>) -> Option<Reach> {
        let at = |(x, y): (f32, f32)| (f64::from(x) + f64::from(self.origin.0), f64::from(y) + f64::from(self.origin.1));
        around(points.into_iter().map(at), self.pen_around() + ROUNDING)
    }

    /// The corners of the logical box `[left, top, right, bottom]`,
    /// wherever a transform turns it.
    fn corners([l, t, r, b]: [i32; 4]) -> [(i32, i32); 4] {
        [(l, t), (r, t), (l, b), (r, b)]
    }

    /// A shape in the logical box `[left, top, right, bottom]` (Rectangle,
    /// Ellipse, an arc) with the pen and the brush, and lines from it to
    /// `more`.
    pub fn shape_reach(&self, sides: [i32; 4], more: &[(i32, i32)]) -> Option<Reach> {
        self.lines_reach(Self::corners(sides).into_iter().chain(more.iter().copied()))
    }

    /// A picture `w` by `h` logical units at (x, y), each pixel of it put
    /// where its own point is mapped to (icons, image lists).
    pub fn picture_reach(&self, x: i32, y: i32, w: i32, h: i32) -> Option<Reach> {
        around(Self::corners([x, y, x.saturating_add(w), y.saturating_add(h)]).map(|p| self.exact(p)), ROUNDING)
    }

    /// A run of raster text at the logical point `at` (its reference
    /// point, for any alignment): `back` and `along` pixels long at most to
    /// the left and to the right ([`raster_run_along`](Self::raster_run_along)),
    /// moved up or down by no more than `rises` in all. `options` and
    /// `rect` are ExtTextOut's.
    pub fn raster_text_reach(&self, face: &FontFace, at: (i32, i32), (back, along): (i64, i64), rises: i64, options: u32, rect: Option<Rect>) -> Option<Reach> {
        const TA_RIGHT_OR_CENTER: u32 = 6;
        let (x, y) = self.exact(at);
        // (What sticks out of the cells: an italic face's shear, an
        // emboldened one's column, the cell's extra pixel, a glyph of
        // another font than the face.)
        let out = f64::from(face.overhang().abs() + face.max_width()) + ROUNDING;
        let (back, along, rises) = (back as f64, along as f64, rises as f64);
        let height = 2.0 * f64::from(face.height) + rises;
        // Only plain text from its left goes one way.
        let left = back + if self.attrs.mirrored() || self.attrs.text_align & TA_RIGHT_OR_CENTER != 0 { along } else { 0.0 };
        let text = around([(x - left, y - height), (x + along, y + height)], out)?;
        let Some(rect) = rect else { return Some(text) };
        // (DrawText's lines round it as `rect` does, ExtTextOut's not.)
        let rounded = [Self::rect, Self::rect_rounded].map(|how| how(self, rect.left, rect.top, rect.right, rect.bottom));
        let rect = rounded[0].union(&rounded[1]);
        let text = if options & crate::win32::ttfont::ETO_CLIPPED != 0 { text.within(rect) } else { text };
        Some(if options & crate::win32::ttfont::ETO_OPAQUE != 0 { text.and(rect) } else { text })
    }

    /// How far a raster run goes at most to the left (lpDx's steps back)
    /// and to the right of its start, in pixels: its characters' own
    /// `advances` with SetTextCharacterExtra's extra (the ones lpDx has no
    /// step for go by them), and lpDx's steps (`dx`, `across` pixels each).
    pub fn raster_run_along(&self, advances: impl Iterator<Item = i32>, dx: Option<&[i32]>, across: f64) -> (i64, i64) {
        let extra = self.raster.extra_sixteenths(self.attrs.char_extra).abs() / 16 + 1;
        let own: i64 = advances.map(|a| i64::from(a.abs()) + extra).sum();
        let steps = |back: bool| -> i64 {
            dx.map_or(0, |dx| dx.iter().filter(|&&d| (d < 0) == back).map(|&d| (f64::from(d).abs() * across).ceil() as i64 + 1).sum())
        };
        (steps(true), own + steps(false))
    }
}

/// Whether OTW is built for its tests, which hold every call to what it
/// told ([`drawing`]).
pub(super) const CHECKED: bool = cfg!(any(test, feature = "testing"));

/// Run `draw`, a call that told `reach` (None: anywhere in `clip`), on
/// `surface`; in the tests of OTW, check that it kept to it.
pub(super) fn drawing<R>(surface: &mut Surface, clip: &Region, reach: Option<Reach>, draw: impl FnOnce(&mut Surface) -> R) -> R {
    #[cfg(any(test, feature = "testing"))]
    {
        // (A section's surface that is written back by what was drawn
        // notes it already.)
        let noted = surface.drawn.is_some();
        if !noted {
            surface.track_drawing();
        }
        let result = draw(surface);
        check(surface, clip, reach);
        if !noted {
            surface.drawn = None;
        }
        return result;
    }
    #[cfg(not(any(test, feature = "testing")))]
    {
        let _ = (clip, reach);
        draw(surface)
    }
}

/// Check that a call drew nowhere outside what it told: its `reach`, else
/// its clip; and all of what it told to cover.
#[cfg(any(test, feature = "testing"))]
fn check(surface: &Surface, clip: &Region, reach: Option<Reach>) {
    let Some(drawn) = surface.drawn.as_ref().filter(|d| d.len() == surface.pixels.len().div_ceil(64)) else { return };
    let told = reach.map_or(clip.clone(), |reach| clip.intersect_rect(&reach.rect));
    let bounds = told.bounds();
    for (at, word) in drawn.iter().enumerate().filter(|(_, word)| **word != 0) {
        for bit in (0..64).filter(|bit| word & (1 << bit) != 0) {
            let index = (at * 64 + bit) as i32;
            let (x, y) = (index % surface.width, index / surface.width);
            assert!(bounds.contains(x, y), "drawn at {x}, {y}, outside {bounds:?} told of {reach:?}");
        }
    }
    if reach.is_some_and(|reach| reach.covers) {
        for rect in told.rects.iter().map(|r| r.intersect(&surface.bounds())) {
            for index in (rect.top..rect.bottom).flat_map(|y| (rect.left..rect.right).map(move |x| (y * surface.width + x) as usize)) {
                assert!(drawn[index / 64] & (1 << (index % 64)) != 0, "{reach:?} told to cover all, not pixel {index}");
            }
        }
    }
}
