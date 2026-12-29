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
//! lines), a program that runs quads, one sample, and nothing `Extra`
//! keeps (stencil, fog, logic op, further draw buffers, float buffers,
//! queries): the merge is the depth test, the alpha test and the blend.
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
/// `complete` and `merge` without `Extra` or samples).
struct Merge<'a> {
    width: usize,
    /// The band's first row: its rows' slices start there.
    row0: i32,
    color: &'a mut [u32],
    depth: &'a mut [f32],
    target: Rules,
}

impl Merge<'_> {
    fn at(&self, f: &raster::Fragment) -> usize {
        (f.y - self.row0) as usize * self.width + f.x as usize
    }

    fn admits(&self, f: &raster::Fragment, early: bool) -> bool {
        match self.target.depth_test {
            Some(func) if early => func.test(f.z.clamp(0.0, 1.0), self.depth[self.at(f)]),
            _ => true,
        }
    }

    fn complete(&mut self, f: &raster::Fragment, (shaded, depth): ([f32; 4], Option<f32>)) -> bool {
        let t = self.target;
        let at = self.at(f);
        let color = shaded.map(|c| c.clamp(0.0, 1.0));
        let z = depth.unwrap_or(f.z);
        if let Some((func, reference)) = t.alpha_test {
            if !func.test(color[3], reference) {
                return false;
            }
        }
        if let Some(func) = t.depth_test {
            let z = z.clamp(0.0, 1.0);
            if !func.test(z, self.depth[at]) {
                return false;
            }
            if t.depth_write {
                self.depth[at] = z;
            }
        }
        self.color[at] = blended(&t.blend, t.premultiplied, color, self.color[at], t.blend_color);
        true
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
        let simple = t.extra.is_none() && t.samples.is_none() && t.texture.is_none() && !t.blend.dual_source() && t.program.as_ref().is_some_and(|p| p.quad.is_some());
        let sized = t.color.len() >= width * height as usize && (t.depth_test.is_none() || t.depth.len() >= width * height as usize);
        if !simple || !sized || !self.points.is_empty() || !self.lines.is_empty() || self.triangles.is_empty() {
            return false;
        }
        // A draw that only blends, its pixels shaded many at a time
        // (`shading::spans`): also on this thread alone, as one band.
        let pixels = if always { u64::MAX } else { self.pixels() };
        let blends = t.depth_test.is_none() && t.alpha_test.is_none() && pixels >= SPAN_PIXELS;
        let wide = t.program.as_ref().filter(|_| blends).and_then(|p| p.wide());
        let split = always || (threads > 1 && pixels >= PARALLEL_PIXELS);
        if !split && wide.is_none() {
            return false;
        }
        let clip = self.setup.clip;
        let (y0, y1) = (clip.y0.max(0), clip.y1.min(height));
        if y1 <= y0 || clip.x1 <= clip.x0 {
            return true;
        }
        let rows = if always { BAND_ROWS } else { ((y1 - y0) / (threads * BANDS_PER_THREAD) as i32).min(MOST_ROWS) };
        let bands = if split { cut(y0, y1, rows) } else { vec![(y0, y1)] };
        if bands.len() < 2 && !always && wide.is_none() {
            return false;
        }
        #[cfg(test)]
        LAST_BANDS.with(|b| b.set(if split { bands.len() } else { 0 }));
        let Pass { target, transformed, setup, triangles, .. } = self;
        // Each band's rows of the colour and depth buffers.
        let mut color = core::mem::take(&mut target.color);
        let mut depth = core::mem::take(&mut target.depth);
        let with_depth = target.depth_test.is_some();
        {
            let mut parts: Vec<Mutex<Option<(&mut [u32], &mut [f32])>>> = Vec::with_capacity(bands.len());
            let (mut colors, mut depths): (&mut [u32], &mut [f32]) = (&mut color[y0 as usize * width..y1 as usize * width], if with_depth { &mut depth[y0 as usize * width..y1 as usize * width] } else { &mut [] });
            for &(b0, b1) in &bands {
                let n = (b1 - b0) as usize * width;
                let (c, rest) = core::mem::take(&mut colors).split_at_mut(n);
                colors = rest;
                let d = if with_depth {
                    let (d, rest) = core::mem::take(&mut depths).split_at_mut(n);
                    depths = rest;
                    d
                } else {
                    &mut []
                };
                parts.push(Mutex::new(Some((c, d))));
            }
            let mut program = target.program.take();
            let early = program.as_ref().is_some_and(|p| p.early_depth);
            if let Some((view, quad)) = program.as_mut().and_then(|p| p.quad_shading()) {
                let template: &crate::win32::d3d11::dxbc::Quad = quad;
                let rules = Rules::of(target);
                let (transformed, setup, triangles): (&[raster::Vertex], &raster::Setup, &[(usize, usize, usize, usize)]) = (transformed, setup, triangles);
                let spans: Vec<(i32, i32)> = triangles.iter().map(|&(a, b, c, _)| rows_of(setup, [&transformed[a], &transformed[b], &transformed[c]])).collect();
                let tallies: Mutex<Vec<Tally>> = Mutex::new(Vec::new());
                let _banded = split.then(|| profile::Timer::start(Counter::BandedUs));
                let job = |i: usize| {
                    let Some((color, depth)) = parts[i].lock().unwrap_or_else(|p| p.into_inner()).take() else { return };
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
                            let mut merge = Merge { width, row0: b0, color, depth, target: rules };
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
        let plane = raster::Plane::new(&setup.viewport, corners);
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
