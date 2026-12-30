//! A big draw of triangles shaded in bands of rows on the processors
//! (#2140), as the D3D11 pixel stage splits its draws (#255): each band
//! rasterizes every triangle of the draw clipped to its rows, in order,
//! gathers and shades its quads in quad registers of its own, and merges
//! them into its rows of the framebuffer. A pixel lies in one band and
//! sees the same fragments in the same order as on one processor, and a
//! fragment's values do not depend on the clip rectangle (the rasterizer
//! steps whole pixels from the triangle's own edges), so the picture is
//! the one a single thread draws, pixel for pixel. Bands are cut between
//! pairs of rows, so a 2x2 quad never straddles two.
//!
//! Only the draws a band can do alone take this: triangles (no points or
//! lines), a program that runs quads, and nothing `Extra` keeps (stencil,
//! fog, logic op, further draw buffers, float buffers, queries): the merge
//! is the depth test, the alpha test and the blend, in each sample's
//! buffers of a multisample framebuffer (#2979: PrusaSlicer's window).
//! A band whose merge is the blend alone and whose program allows it takes
//! its pixels many at a time instead of by quad (`shading::spans`).
//! egui's frames (wgpu's OpenGL backend) are such draws: a frame shaded
//! 1.5 to 4.7 million fragments for a 1024x652 window on one thread.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::Mutex;

use super::{with_flat_values, Pass, Target};
use crate::win32::opengl::{
    profile::{self, Counter},
    shading::{
        spans::{Batch, Mix, Rows},
        QuadShading,
    },
};
use crate::win32::raster;

/// Draws smaller than this (pixels of their box on the screen) stay on
/// one thread: splitting costs each band a pass over every triangle.
/// TextureCraft's New Project dialog (#2052) is 55 draws, most of them
/// panels and rows of text smaller than 64k pixels: left on one thread
/// they took 100 ms of a 380 ms frame on 4 processors for 8% of its
/// fragments; split from 4k pixels, 16 ms.
const PARALLEL_PIXELS: u64 = 4 * 1024;
/// Draws of this many triangles are split however few pixels they cover:
/// their time goes to setting the triangles up. PrusaSlicer's preview of
/// a small cube (#2979) is 68,000 triangles on 3,000 pixels, 140 ms a
/// frame one after another, half of them facing away. On one processor
/// they are one band, for leaving those out at once.
const MANY_TRIANGLES: usize = 512;
/// Draws smaller than this are not worth making their shader ready for
/// many pixels at a time (`shading::spans`): that costs about what a few
/// hundred fragments do a quad at a time.
const SPAN_PIXELS: u64 = 256;
/// The fewest rows a band has (even: pairs of rows).
const BAND_ROWS: i32 = 8;
/// Bands per processor: the helpers take them as they come free, so a
/// band of many fragments does not leave the others waiting.
const BANDS_PER_THREAD: usize = 4;
/// The most rows a band has: a band is a few milliseconds of work (on
/// bare metal a helper gives way to other tasks, the desktop, only
/// between parts); 16 rows of a 1024-pixel window with egui's overdraw
/// are about 30k fragments.
const MOST_ROWS: i32 = 16;

#[cfg(test)]
thread_local! {
    /// Tests: draw on one thread only (to compare).
    pub(in crate::win32::opengl) static NO_BANDS: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    /// Tests: split even a small draw, into bands of `BAND_ROWS`.
    pub(in crate::win32::opengl) static ALWAYS_BANDS: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    /// Tests: the bands the last draw on this thread was split into (0:
    /// it was not).
    pub(in crate::win32::opengl) static LAST_BANDS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// The rows `y0..y1` cut into bands of about `rows` rows, each but the
/// last ending on an even row.
pub(in crate::win32::opengl) fn cut(y0: i32, y1: i32, rows: i32) -> Vec<(i32, i32)> {
    let rows = (rows.max(BAND_ROWS) + 1) & !1;
    let mut bands = Vec::new();
    let mut start = y0;
    while start < y1 {
        let end = ((start + rows) & !1).min(y1);
        let end = if end <= start { y1 } else { end };
        bands.push((start, end));
        start = end;
    }
    bands
}

/// What a band counts, added to the frame trace's counters at its end
/// (an atomic add a fragment from every processor would be slower).
#[derive(Default)]
struct Tally {
    fragments: u64,
    admitted: u64,
    quads: u64,
    pixel_lanes: u64,
    merged: u64,
    #[cfg(test)]
    helper_lanes: u32,
}

/// The target's state the merge reads (copied: `Target` holds the
/// program, which stays on the calling thread).
#[derive(Clone, Copy)]
struct Rules {
    alpha_test: Option<(raster::Compare, f32)>,
    depth_test: Option<raster::Compare>,
    depth_write: bool,
    blend: raster::Blend,
    blend_color: [f32; 4],
    /// The blend is [`PREMULTIPLIED`] (`blended`).
    premultiplied: bool,
}

impl Rules {
    fn of(t: &Target) -> Rules {
        Rules { alpha_test: t.alpha_test, depth_test: t.depth_test, depth_write: t.depth_write, blend: t.blend, blend_color: t.blend_color, premultiplied: t.blend == PREMULTIPLIED }
    }

    /// The depth test and write, and the blend, at `at` of one sample's
    /// buffers: whether the fragment was kept.
    #[inline(always)]
    fn merge(&self, colors: &mut [u32], depths: &mut [f32], at: usize, z: f32, color: [f32; 4]) -> bool {
        if let Some(func) = self.depth_test {
            let z = z.clamp(0.0, 1.0);
            if !func.test(z, depths[at]) {
                return false;
            }
            if self.depth_write {
                depths[at] = z;
            }
        }
        colors[at] = blended(&self.blend, self.premultiplied, color, colors[at], self.blend_color);
        true
    }
}

/// The blend egui's frames are drawn with (wgpu's OpenGL backend):
/// premultiplied alpha, `ONE, ONE_MINUS_SRC_ALPHA` for the colour and
/// `ONE_MINUS_DST_ALPHA, ONE` for alpha, every channel written.
pub(in crate::win32::opengl) const PREMULTIPLIED: raster::Blend = raster::Blend {
    enabled: true,
    src_rgb: raster::Factor::One,
    dst_rgb: raster::Factor::InvSrcAlpha,
    op_rgb: raster::BlendOp::Add,
    src_alpha: raster::Factor::InvDstAlpha,
    dst_alpha: raster::Factor::One,
    op_alpha: raster::BlendOp::Add,
    write_mask: 15,
};

/// The pixel a shaded colour (clamped to [0, 1]) makes blended over
/// `dst` by `blend`. With `premultiplied` (the blend is
/// [`PREMULTIPLIED`]) the same sums as `Blend::apply` without going
/// through its factors one channel at a time, and a colour of all zeros
/// (egui's glyph and shadow quads are mostly that) leaves `dst` as it is:
/// it adds 0 and keeps all of `dst`, and a packed colour unpacked and
/// packed again is itself.
#[inline]
pub(in crate::win32::opengl) fn blended(blend: &raster::Blend, premultiplied: bool, color: [f32; 4], dst: u32, blend_color: [f32; 4]) -> u32 {
    if !premultiplied {
        return raster::pack_argb(blend.apply(color, raster::unpack_argb(dst), blend_color));
    }
    if color == [0.0; 4] {
        return dst;
    }
    let d = raster::unpack_argb(dst);
    let rest = 1.0 - color[3];
    let rgb = |c: usize| color[c] * 1.0 + d[c] * rest;
    raster::pack_argb([rgb(0), rgb(1), rgb(2), color[3] * (1.0 - d[3]) + d[3] * 1.0])
}

/// The per-fragment stage a band does: the early depth test, the alpha
/// test, the depth test and write, and the blend (`Target::admits`,
/// `complete`, `merge` and `merge_samples` without `Extra`).
struct Merge<'a> {
    width: usize,
    /// The band's first row: its rows' slices start there.
    row0: i32,
    color: &'a mut [u32],
    depth: &'a mut [f32],
    target: Rules,
    sampling: Option<Sampling>,
    /// The samples past the first: the band's rows of each one's colour
    /// and depth.
    others: Vec<(&'a mut [u32], &'a mut [f32])>,
}

/// A multisample framebuffer's part of the merge (`Target::merge_samples`).
#[derive(Clone, Copy)]
struct Sampling {
    count: u32,
    /// The samples a fragment may write.
    coverage: u32,
    alpha_to_coverage: bool,
    alpha_to_one: bool,
}

impl Sampling {
    fn of(t: &Target) -> Option<Sampling> {
        let count = t.samples.as_ref()?.count;
        Some(Sampling { count, coverage: t.coverage & super::samples_mask(count), alpha_to_coverage: t.alpha_to_coverage, alpha_to_one: t.alpha_to_one })
    }
}

/// `buffer`'s rows of each band (none of an empty one).
fn banded<'a, T>(buffer: &'a mut [T], width: usize, bands: &[(i32, i32)]) -> Vec<&'a mut [T]> {
    let empty = buffer.is_empty();
    let mut rest = buffer.get_mut(bands.first().map_or(0, |b| b.0) as usize * width..).unwrap_or_default();
    let mut parts = Vec::with_capacity(bands.len());
    for &(b0, b1) in bands {
        let (part, after) = core::mem::take(&mut rest).split_at_mut(if empty { 0 } else { (b1 - b0) as usize * width });
        parts.push(part);
        rest = after;
    }
    parts
}

impl Merge<'_> {
    fn at(&self, f: &raster::Fragment) -> usize {
        (f.y - self.row0) as usize * self.width + f.x as usize
    }

    fn admits(&self, f: &raster::Fragment, early: bool) -> bool {
        match self.target.depth_test {
            // (Each sample has a depth of its own.)
            Some(func) if early && self.sampling.is_none() => func.test(f.z.clamp(0.0, 1.0), self.depth[self.at(f)]),
            _ => true,
        }
    }

    fn complete(&mut self, f: &raster::Fragment, (shaded, depth): ([f32; 4], Option<f32>)) -> bool {
        let t = self.target;
        let at = self.at(f);
        let mut color = shaded.map(|c| c.clamp(0.0, 1.0));
        let z = depth.unwrap_or(f.z);
        if let Some((func, reference)) = t.alpha_test {
            if !func.test(color[3], reference) {
                return false;
            }
        }
        let Some(s) = self.sampling else { return t.merge(self.color, self.depth, at, z, color) };
        // As `Target::merge_samples`.
        let mut mask = f.mask & s.coverage;
        if s.alpha_to_coverage {
            mask &= super::samples_mask((color[3].clamp(0.0, 1.0) * s.count as f32).round() as u32);
        }
        if s.alpha_to_one {
            color[3] = 1.0;
        }
        let positions = raster::sample_positions(s.count);
        let mut merged = false;
        for k in (0..s.count as usize).filter(|k| mask & (1 << k) != 0) {
            let (ox, oy) = positions.get(k).copied().unwrap_or((0.5, 0.5));
            let zk = z + f.dz[0] * (ox - 0.5) + f.dz[1] * (oy - 0.5);
            merged |= if k == 0 {
                t.merge(self.color, self.depth, at, zk, color)
            } else if let Some((colors, depths)) = self.others.get_mut(k - 1) {
                t.merge(colors, depths, at, zk, color)
            } else {
                false
            };
        }
        merged
    }
}

impl Pass {
    /// Draw its triangles in bands of rows on the processors, when it is
    /// a draw that can be (see the module): whether it was.
    pub(super) fn run_in_bands(&mut self) -> bool {
        #[cfg(test)]
        LAST_BANDS.with(|b| b.set(0));
        #[cfg(test)]
        if NO_BANDS.with(core::cell::Cell::get) {
            return false;
        }
        #[cfg(test)]
        let always = ALWAYS_BANDS.with(core::cell::Cell::get);
        #[cfg(not(test))]
        let always = false;
        let threads = crate::platform::parallel::threads();
        let t = &self.target;
        let (width, height) = (t.width as usize, t.height as i32);
        let simple = t.extra.is_none() && t.texture.is_none() && !t.blend.dual_source() && t.program.as_ref().is_some_and(|p| p.quad.is_some());
        let whole = |color: &[u32], depth: &[f32]| color.len() >= width * height as usize && (t.depth_test.is_none() || depth.len() >= width * height as usize);
        let sized = whole(&t.color, &t.depth) && t.samples.iter().flat_map(|s| &s.planes).all(|p| whole(&p.color, &p.depth));
        if !simple || !sized || !self.points.is_empty() || !self.lines.is_empty() || self.triangles.is_empty() {
            return false;
        }
        // A draw that only blends, its pixels shaded many at a time
        // (`shading::spans`): also on this thread alone, as one band.
        let pixels = if always { u64::MAX } else { self.pixels() };
        let blends = t.samples.is_none() && t.depth_test.is_none() && t.alpha_test.is_none() && pixels >= SPAN_PIXELS;
        let wide = t.program.as_ref().filter(|_| blends).and_then(|p| p.wide());
        let many = self.triangles.len() >= MANY_TRIANGLES;
        let split = always || (threads > 1 && (many || pixels >= PARALLEL_PIXELS));
        if !split && !many && wide.is_none() {
            return false;
        }
        let clip = self.setup.clip;
        let (y0, y1) = (clip.y0.max(0), clip.y1.min(height));
        if y1 <= y0 || clip.x1 <= clip.x0 {
            return true;
        }
        let rows = if always || pixels < PARALLEL_PIXELS { BAND_ROWS } else { ((y1 - y0) / (threads * BANDS_PER_THREAD) as i32).min(MOST_ROWS) };
        let bands = if split { cut(y0, y1, rows) } else { vec![(y0, y1)] };
        if bands.len() < 2 && !always && !many && wide.is_none() {
            return false;
        }
        #[cfg(test)]
        LAST_BANDS.with(|b| b.set(if split { bands.len() } else { 0 }));
        let Pass { target, transformed, setup, triangles, .. } = self;
        // Each band's rows of the colour and depth buffers.
        let mut color = core::mem::take(&mut target.color);
        let mut depth = core::mem::take(&mut target.depth);
        let with_depth = target.depth_test.is_some();
        let sampling = Sampling::of(target);
        let mut samples = target.samples.take();
        {
            type Buffers<'a> = (&'a mut [u32], &'a mut [f32]);
            let rows = |color, depth| banded(color, width, &bands).into_iter().zip(banded(if with_depth { depth } else { &mut [] }, width, &bands));
            let mut others: Vec<Vec<Buffers>> = bands.iter().map(|_| Vec::new()).collect();
            for plane in samples.iter_mut().flat_map(|s| &mut s.planes) {
                for (band, buffers) in others.iter_mut().zip(rows(&mut plane.color[..], &mut plane.depth[..])) {
                    band.push(buffers);
                }
            }
            let parts: Vec<Mutex<Option<(Buffers, Vec<Buffers>)>>> = rows(&mut color[..], &mut depth[..]).zip(others).map(|part| Mutex::new(Some(part))).collect();
            let mut program = target.program.take();
            let early = program.as_ref().is_some_and(|p| p.early_depth);
            if let Some((view, quad)) = program.as_mut().and_then(|p| p.quad_shading()) {
                let template: &crate::win32::d3d11::dxbc::Quad = quad;
                let rules = Rules::of(target);
                let (transformed, setup, triangles): (&[raster::Vertex], &raster::Setup, &[(usize, usize, usize, usize)]) = (transformed, setup, triangles);
                // The triangles that may draw something, and their rows.
                let corners = |&(a, b, c, _): &(usize, usize, usize, usize)| [&transformed[a], &transformed[b], &transformed[c]];
                let drawing: Vec<(usize, usize, usize, usize)>;
                let spans: Vec<(i32, i32)>;
                let triangles = if wide.is_some() {
                    spans = triangles.iter().map(|t| rows_of(setup, corners(t))).collect();
                    triangles
                } else {
                    (drawing, spans) = triangles.iter().filter_map(|t| Some((*t, raster::extent::rows(setup, corners(t))?))).unzip();
                    &drawing
                };
                let tallies: Mutex<Vec<Tally>> = Mutex::new(Vec::new());
                let _banded = split.then(|| profile::Timer::start(Counter::BandedUs));
                let job = |i: usize| {
                    let Some(((color, depth), others)) = parts[i].lock().unwrap_or_else(|p| p.into_inner()).take() else { return };
                    let _doing = std::doing("gl bands");
                    let _band = split.then(|| profile::Timer::start(Counter::BandsUs));
                    let (b0, b1) = bands[i];
                    let clip = raster::Rect::new(clip.x0, b0, clip.x1, b1);
                    let tally = match wide.as_ref() {
                        Some(wide) => {
                            let mix = Mix { blend: rules.blend, color: rules.blend_color, premultiplied: rules.premultiplied };
                            wide_band(Batch::new(&view, wide, mix), Rows { color, width, first: b0 }, transformed, setup, triangles, &spans, clip)
                        }
                        None => {
                            let mut merge = Merge { width, row0: b0, color, depth, target: rules, sampling, others };
                            band(&view, template.clone(), &mut merge, early, transformed, setup, triangles, &spans, clip)
                        }
                    };
                    tallies.lock().unwrap_or_else(|p| p.into_inner()).push(tally);
                };
                crate::platform::parallel::run(bands.len(), &job);
                let tallies = tallies.into_inner().unwrap_or_else(|p| p.into_inner());
                if profile::on() {
                    let sum = |f: fn(&Tally) -> u64| tallies.iter().map(f).sum::<u64>();
                    profile::add(Counter::Fragments, sum(|t| t.fragments));
                    if split {
                        profile::add(Counter::BandedFragments, sum(|t| t.fragments));
                    }
                    profile::add(Counter::Admitted, sum(|t| t.admitted));
                    profile::add(Counter::Quads, sum(|t| t.quads));
                    profile::add(Counter::PixelLanes, sum(|t| t.pixel_lanes));
                    profile::add(Counter::Merged, sum(|t| t.merged));
                    profile::add(Counter::Banded, u64::from(split));
                    profile::add(Counter::Wide, u64::from(wide.is_some()));
                }
                #[cfg(test)]
                for t in &tallies {
                    crate::win32::opengl::shading::QUADS.with(|n| {
                        let (q, h, p) = n.get();
                        n.set((q + t.quads as u32, h + t.helper_lanes, p + t.pixel_lanes as u32));
                    });
                }
            }
            target.program = program;
        }
        target.color = color;
        target.depth = depth;
        target.samples = samples;
        true
    }

    /// About how many pixels its triangles cover at most: their box on the
    /// screen, or the whole framebuffer when a corner is clipped (0 for
    /// points and lines). For `slow::start_off_cpu` (#168), and whether
    /// a draw is worth splitting into bands.
    pub(in crate::win32::opengl) fn pixels(&self) -> u64 {
        if self.skip {
            return 0;
        }
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(a, b, c, _) in &self.triangles {
            for i in [a, b, c] {
                let Some((x, y)) = self.transformed.get(i).and_then(|v| raster::on_screen(&self.setup, v.position)) else {
                    return u64::from(self.size.0) * u64::from(self.size.1);
                };
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
        }
        if x1 < x0 {
            return 0;
        }
        let width = (x1.min(w) - x0.max(0.0)).max(0.0);
        let height = (y1.min(h) - y0.max(0.0)).max(0.0);
        (width * height) as u64
    }
}

/// The rows a triangle may have fragments on, `top..bottom` with a row
/// to spare each side (the rasterizer's box is its corners' whole
/// pixels); all of them when a corner is clipped (its polygon is cut).
fn rows_of(setup: &raster::Setup, corners: [&raster::Vertex; 3]) -> (i32, i32) {
    let (mut top, mut bottom) = (f32::MAX, f32::MIN);
    for v in corners {
        let Some((_, y)) = raster::on_screen(setup, v.position) else { return (i32::MIN, i32::MAX) };
        (top, bottom) = (top.min(y), bottom.max(y));
    }
    if !(top.is_finite() && bottom.is_finite()) || top < -1.0e9 || bottom > 1.0e9 {
        return (i32::MIN, i32::MAX);
    }
    (top.floor() as i32 - 1, bottom.ceil() as i32 + 2)
}

/// `band` for a draw whose pixels are shaded many at a time (#2140): its
/// triangles into `batch`, in order.
fn wide_band(
    mut batch: Batch,
    mut rows: Rows,
    transformed: &[raster::Vertex],
    setup: &raster::Setup,
    triangles: &[(usize, usize, usize, usize)],
    spans: &[(i32, i32)],
    clip: raster::Rect,
) -> Tally {
    let mut setup_here = setup.clone();
    setup_here.clip = clip;
    for (&(a, b, c, provoking), &(top, bottom)) in triangles.iter().zip(spans) {
        if bottom <= clip.y0 || top >= clip.y1 {
            continue;
        }
        // The third corner's flat values, as `band`.
        let stand_in;
        let (index, third) = match [a, b, c].iter().position(|&i| i == provoking) {
            Some(index) => (index, &transformed[c]),
            None => {
                stand_in = with_flat_values(&transformed[c], &transformed[provoking], &setup.flat);
                (2, &stand_in)
            }
        };
        batch.triangle(&setup_here, [&transformed[a], &transformed[b], third], index, &mut rows);
    }
    batch.flush(&mut rows);
    let n = batch.fragments;
    Tally { fragments: n, admitted: n, quads: batch.quads, pixel_lanes: n, merged: n, ..Tally::default() }
}

/// One band: every triangle rasterized within `clip` (the band's rows),
/// its fragments gathered into quads, shaded and merged, triangle after
/// triangle as `Pass::run` does them.
#[allow(clippy::too_many_arguments)]
fn band(
    view: &QuadShading,
    mut quad: crate::win32::d3d11::dxbc::Quad,
    merge: &mut Merge,
    early: bool,
    transformed: &[raster::Vertex],
    setup: &raster::Setup,
    triangles: &[(usize, usize, usize, usize)],
    spans: &[(i32, i32)],
    clip: raster::Rect,
) -> Tally {
    let mut tally = Tally::default();
    let mut setup_here = setup.clone();
    setup_here.clip = clip;
    let flat = &setup.flat;
    let mut pending = raster::quads::Quads::new(clip);
    let mut scratch = Vec::new();
    // The textures by name, resolved once for the band's quads.
    let bound = view.bound();
    let mut shade = |pending: &mut raster::quads::Quads, merge: &mut Merge, plane: Option<&raster::Plane>, tally: &mut Tally| {
        tally.quads += pending.quads.len() as u64;
        for k in 0..pending.quads.len() {
            let lanes = pending.quads[k].1;
            let timer = profile::Timer::start(Counter::ShadeUs);
            let (kept, helpers) = view.shade_with(&bound, &mut quad, pending, lanes, plane, flat, &mut scratch);
            drop(timer);
            let _timer = profile::Timer::start(Counter::MergeUs);
            let pixels = lanes.iter().filter(|&&i| i != u32::MAX).count() as u64;
            tally.pixel_lanes += pixels;
            #[cfg(test)]
            {
                tally.helper_lanes += if helpers { 4 - pixels as u32 } else { 0 };
            }
            #[cfg(not(test))]
            let _ = helpers;
            for (l, &index) in lanes.iter().enumerate() {
                if kept & (1 << l) != 0 {
                    tally.merged += 1;
                    merge.complete(&pending.whole(index), QuadShading::lane(&quad, l));
                }
            }
        }
        pending.clear();
    };
    for (&(a, b, c, provoking), &(top, bottom)) in triangles.iter().zip(spans) {
        // Not in the band: left before its plane is made.
        if bottom <= clip.y0 || top >= clip.y1 {
            continue;
        }
        // As `Pass::run`: a quad's first triangle leaves out its
        // provoking (last) vertex, its third corner takes its flat values.
        let stand_in;
        let (index, third) = match [a, b, c].iter().position(|&i| i == provoking) {
            Some(index) => (index, &transformed[c]),
            None => {
                stand_in = with_flat_values(&transformed[c], &transformed[provoking], flat);
                (2, &stand_in)
            }
        };
        let corners = [&transformed[a], &transformed[b], third];
        let plane = view.takes_derivatives().then(|| raster::Plane::new(&setup.viewport, corners)).flatten();
        raster::triangle(&setup_here, corners, index, &mut |f| {
            tally.fragments += 1;
            if !merge.admits(f, early) {
                return;
            }
            tally.admitted += 1;
            if !pending.takes(f) {
                shade(&mut pending, merge, plane.as_ref(), &mut tally);
            }
            pending.push(f);
        });
        shade(&mut pending, merge, plane.as_ref(), &mut tally);
    }
    tally
}
