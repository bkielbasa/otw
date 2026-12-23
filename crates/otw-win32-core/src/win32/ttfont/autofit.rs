//! A light fit of an unhinted outline to the pixel grid (#1766).
//!
//! Selawik, OTW's Segoe UI, has no hinting programs: scaled as it is, a
//! vertical stem falls at any phase of a pixel, so one stem of a word is
//! a crisp column and the next two grey half columns, and the x-height
//! and baseline smear over two rows. Windows' Segoe UI is hinted. Where
//! Selawik stands in for it (`segoe_ui::stands_in`) OTW fits each glyph
//! itself before scan conversion, without touching an advance, a metric
//! or a box Windows measured (only the pixels drawn change):
//!
//! - up the page, the face's blue zones (the baseline, the x-height, the
//!   cap height, the ascender and the descender, each a flat height and
//!   the overshoot of its round letters) go to whole pixel rows, an
//!   overshoot under half a pixel onto its flat row; then each horizontal
//!   stem (a crossbar, a bowl's top) is a whole number of rows from its
//!   edge in a zone, or on a row of its own;
//! - across, each vertical stem (two near-vertical edges facing each
//!   other) gets the face's stem width at this size where it is near it,
//!   rounded to a whole pixel (a third of a pixel with ClearType, whose
//!   subpixels are the grid), and its left edge on that grid;
//! - every other point moves as the fitted edges around it do (linearly
//!   between them, as the nearest one beyond them).
//!
//! The fit is deterministic, from the outline alone, and kept per face,
//! size and glyph (`FitCache`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::sync::Arc;

use crate::win32::fonts::FaceData;

/// Outlines in pixels, y up the page: (x, y, on the curve).
pub type Contours = Vec<Vec<(f64, f64, bool)>>;

/// The sizes (pixels per em) fitted: UI text. Larger glyphs have stems
/// several pixels wide whose phase does not show.
pub const SIZES: core::ops::RangeInclusive<i32> = 6..=48;

/// A face's zones and stems in font units, measured from its own letters.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Zones {
    /// (flat height, the overshoot of its round letters: equal where none)
    pub blues: Vec<(f64, f64)>,
    /// The vertical stem of 'l', the horizontal one of 'H''s crossbar.
    pub stem: f64,
    pub bar: f64,
}

/// The fits a face has made: its zones once, each glyph at a size once.
#[derive(Default)]
pub struct FitCache {
    zones: Option<Arc<Zones>>,
    glyphs: HashMap<(i32, u16, bool), Arc<Contours>>,
}

/// A near-vertical (or near-horizontal) stretch of a contour: where it
/// is across, the extent it covers along, and which way it runs.
#[derive(Clone, Copy, Debug)]
struct Edge {
    at: f64,
    from: f64,
    to: f64,
    rising: bool,
}

/// The edges of `contours` along one axis (`vertical`: x stays, y
/// changes) at least `min` long: control polygon sides within a twelfth
/// of upright, consecutive ones running the same way taken together.
fn edges(contours: &Contours, vertical: bool, min: f64) -> Vec<Edge> {
    let mut out = Vec::new();
    for contour in contours {
        let n = contour.len();
        if n < 2 {
            continue;
        }
        let along = |p: &(f64, f64, bool)| if vertical { (p.0, p.1) } else { (p.1, p.0) };
        let mut current: Option<(f64, f64, f64, f64, bool)> = None; // (sum of at * length, length, from, to, rising)
        let flush = |c: Option<(f64, f64, f64, f64, bool)>, out: &mut Vec<Edge>| {
            if let Some((sum, length, from, to, rising)) = c {
                if length >= min {
                    out.push(Edge { at: sum / length, from: from.min(to), to: from.max(to), rising });
                }
            }
        };
        for i in 0..n {
            let (a, b) = (along(&contour[i]), along(&contour[(i + 1) % n]));
            let (across, length) = (b.0 - a.0, b.1 - a.1);
            if length == 0.0 || across.abs() * 12.0 > length.abs() {
                flush(current.take(), &mut out);
                continue;
            }
            let rising = length > 0.0;
            let at = (a.0 + b.0) / 2.0;
            current = match current {
                Some((sum, l, from, _, r)) if r == rising && (sum / l - at).abs() * 12.0 <= l + length.abs() => Some((sum + at * length.abs(), l + length.abs(), from, b.1, r)),
                c => {
                    flush(c, &mut out);
                    Some((at * length.abs(), length.abs(), a.1, b.1, rising))
                }
            };
        }
        flush(current.take(), &mut out);
    }
    out
}

/// Stems: an edge with the ink after it (`rising` false on the far side)
/// paired with the nearest facing one at most `widest` on, the two
/// overlapping along for a third of the shorter. (`near`, `far`.)
fn stems(edges: &[Edge], near_rising: bool, widest: f64) -> Vec<(f64, f64)> {
    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    for (i, a) in edges.iter().enumerate().filter(|(_, e)| e.rising == near_rising) {
        for (j, b) in edges.iter().enumerate().filter(|(_, e)| e.rising != near_rising) {
            let width = b.at - a.at;
            let overlap = a.to.min(b.to) - a.from.max(b.from);
            if width > 0.0 && width <= widest && overlap * 3.0 >= (a.to - a.from).min(b.to - b.from) {
                pairs.push((width, i, j));
            }
        }
    }
    pairs.sort_by(|x, y| x.partial_cmp(y).unwrap_or(core::cmp::Ordering::Equal));
    let mut used = vec![false; edges.len()];
    let mut out = Vec::new();
    for (_, i, j) in pairs {
        if !used[i] && !used[j] {
            used[i] = true;
            used[j] = true;
            out.push((edges[i].at, edges[j].at));
        }
    }
    out
}

/// Where a coordinate goes given fitted ones `anchors` (from, to), sorted
/// and rising: between two linearly, beyond them as the nearest moves.
fn mapped(anchors: &[(f64, f64)], v: f64) -> f64 {
    match anchors.iter().position(|a| a.0 >= v) {
        None => anchors.last().map_or(v, |a| v + a.1 - a.0),
        Some(0) => v + anchors[0].1 - anchors[0].0,
        Some(k) => {
            let (a, b) = (anchors[k - 1], anchors[k]);
            if b.0 - a.0 <= f64::EPSILON {
                b.1
            } else {
                a.1 + (v - a.0) * (b.1 - a.1) / (b.0 - a.0)
            }
        }
    }
}

/// `anchors` sorted by where they were, without one that would fold the
/// outline (land before the one before it) or repeat a place.
fn ordered(mut anchors: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    anchors.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for a in anchors {
        match out.last() {
            Some(last) if (a.0 - last.0).abs() < 1e-9 || a.1 < last.1 => {}
            _ => out.push(a),
        }
    }
    out
}

fn snap(v: f64, grid: f64) -> f64 {
    (v / grid).round() * grid
}

/// A stem's fitted width: the face's own at this size where it is within
/// a third of it, else its own; to the grid, at least one step of it.
fn width(w: f64, standard: f64, grid: f64) -> f64 {
    let w = if standard > 0.0 && (w - standard).abs() * 3.0 <= standard { standard } else { w };
    snap(w, grid).max(grid)
}

/// The face's zones and stem widths, from 'x', 'H', 'o', 'O', 'l', 'p'.
pub fn zones(data: &FaceData) -> Zones {
    let extent = |c: char| {
        let glyph = data.glyph_index(c as u32);
        let points: Vec<(f32, f32)> = if glyph == 0 { Vec::new() } else { data.outline(glyph).into_iter().flatten().map(|(x, y, _)| (x, y)).collect() };
        if points.is_empty() {
            return None;
        }
        let low = points.iter().map(|p| p.1).fold(f32::MAX, f32::min);
        let high = points.iter().map(|p| p.1).fold(f32::MIN, f32::max);
        let left = points.iter().map(|p| p.0).fold(f32::MAX, f32::min);
        let right = points.iter().map(|p| p.0).fold(f32::MIN, f32::max);
        Some((f64::from(low), f64::from(high), f64::from(left), f64::from(right)))
    };
    let mut blues = Vec::new();
    let o = extent('o');
    blues.push((0.0, o.map_or(0.0, |o| o.0.min(0.0))));
    if let Some(x) = extent('x') {
        blues.push((x.1, o.map_or(x.1, |o| o.1.max(x.1))));
    }
    if let Some(h) = extent('H') {
        blues.push((h.1, extent('O').map_or(h.1, |o| o.1.max(h.1))));
    }
    if let Some(l) = extent('l') {
        blues.push((l.1, l.1));
    }
    if let Some(p) = extent('p') {
        blues.push((p.0, p.0));
    }
    let upem = f64::from(data.units_per_em.max(1));
    let unit = |c: &[Vec<(f32, f32, bool)>]| -> Contours { c.iter().map(|c| c.iter().map(|&(x, y, on)| (f64::from(x), f64::from(y), on)).collect()).collect() };
    let outline = |c: char| unit(&data.outline(data.glyph_index(c as u32)));
    let stem = stems(&edges(&outline('l'), true, upem / 20.0), true, upem / 4.0).first().map_or(0.0, |s| s.1 - s.0);
    let bar = stems(&edges(&outline('H'), false, upem / 20.0), false, upem / 4.0).first().map_or(0.0, |s| s.1 - s.0);
    Zones { blues, stem, bar }
}

/// The outline (pixels, y up, at `scale` pixels per font unit) fitted:
/// zones and horizontal stems to whole rows, vertical stems to `grid`
/// (1, or a third with ClearType).
pub fn fit(contours: &Contours, zones: &Zones, scale: f64, grid: f64) -> Contours {
    // Up the page: the zones' flats to rows, a small overshoot onto them.
    let mut blue_anchors = Vec::new();
    for &(flat, over) in &zones.blues {
        let (f, o) = (flat * scale, over * scale);
        let to = f.round();
        blue_anchors.push((f, to));
        if (o - f).abs() > 1e-9 {
            let beyond = o - f;
            let rounded = if beyond.abs() < 0.5 { 0.0 } else { beyond.round() };
            blue_anchors.push((o, to + rounded));
        }
    }
    let in_zone = |y: f64| {
        zones.blues.iter().any(|&(flat, over)| {
            let (a, b) = ((flat * scale).min(over * scale), (flat * scale).max(over * scale));
            y >= a - 0.1 && y <= b + 0.1
        })
    };
    let blues = ordered(blue_anchors.clone());
    let mut rows = blue_anchors;
    let bar = zones.bar * scale;
    for (bottom, top) in stems(&edges(contours, false, 0.4), false, (bar * 2.5).max(1.5)) {
        let h = width(top - bottom, bar, 1.0);
        let (b, t) = (mapped(&blues, bottom), mapped(&blues, top));
        let (b, t) = match (in_zone(bottom), in_zone(top)) {
            (_, true) => (t - h, t),
            (true, false) => (b, b + h),
            _ => {
                let low = ((b + t) / 2.0 - h / 2.0).round();
                (low, low + h)
            }
        };
        rows.push((bottom, b));
        rows.push((top, t));
    }
    let rows = ordered(rows);
    // Across: the stems.
    let stem = zones.stem * scale;
    let mut columns = Vec::new();
    for (left, right) in stems(&edges(contours, true, 0.4), true, (stem * 2.5).max(1.5)) {
        let w = width(right - left, stem, grid);
        let l = snap((left + right) / 2.0 - w / 2.0, grid);
        columns.push((left, l));
        columns.push((right, l + w));
    }
    let columns = ordered(columns);
    contours.iter().map(|c| c.iter().map(|&(x, y, on)| (mapped(&columns, x), mapped(&rows, y), on)).collect()).collect()
}

/// The fitted outline of `glyph` at `ppem` (`contours` in 64ths of a
/// pixel, y up: `Font::whole_em_outline`), from the face's cache.
pub fn fitted(data: &FaceData, glyph: u16, ppem: i32, cleartype: bool, contours: &[Vec<(i32, i32, bool)>]) -> Arc<Contours> {
    let key = (ppem, glyph, cleartype);
    let known = {
        let cache = data.fits.lock().expect("fit cache");
        if let Some(found) = cache.glyphs.get(&key) {
            return found.clone();
        }
        cache.zones.clone()
    };
    let zones = known.unwrap_or_else(|| {
        let measured = Arc::new(zones(data));
        data.fits.lock().expect("fit cache").zones = Some(measured.clone());
        measured
    });
    let pixels: Contours = contours.iter().map(|c| c.iter().map(|&(x, y, on)| (f64::from(x) / 64.0, f64::from(y) / 64.0, on)).collect()).collect();
    let scale = f64::from(ppem) / f64::from(data.units_per_em.max(1));
    let out = Arc::new(fit(&pixels, &zones, scale, if cleartype { 1.0 / 3.0 } else { 1.0 }));
    let mut cache = data.fits.lock().expect("fit cache");
    // A program asking for many sizes does not keep them all.
    if cache.glyphs.len() >= 8192 {
        cache.glyphs.clear();
    }
    cache.glyphs.insert(key, out.clone());
    out
}

#[cfg(test)]
#[path = "autofit_tests.rs"]
mod tests;
