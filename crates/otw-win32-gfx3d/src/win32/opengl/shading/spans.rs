//! Triangles shaded many pixels at a time (#2140).
//!
//! What was left of an egui frame's time was the way each fragment took:
//! rasterized on its own through a call, gathered into its quad, its
//! values copied into the quad's inputs, the shader's steps run for four
//! lanes, each colour blended alone. A program that runs straight and
//! takes no derivatives (`dxbc::wide`) does not need its fragments by
//! quad: here the rows of a draw's triangles (`raster::spans`) fill the
//! shader's input columns directly, up to [`WIDE`] pixels, of as many rows
//! and triangles as it takes, are shaded at once, and each row's piece is
//! blended into the framebuffer in one loop, the pieces in the order they
//! were drawn (a pixel two triangles cover is in two pieces, never twice in
//! one).
//!
//! For draws whose merge is the blend alone: no depth, alpha or other
//! tests. Each step is the arithmetic of the quads' way, so the picture is
//! the same, pixel for pixel (`tests_spans`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::{
    context::bands::blended,
    profile::{self, Counter},
};
use super::{Bound, FragmentProgram, QuadShading, Source};
use crate::win32::{
    d3d11::dxbc::wide::{Column, Wide, WIDE},
    raster::{
        self,
        spans::{Covered, Spans, Weights},
    },
};

#[cfg(test)]
thread_local! {
    /// Tests: no draw's pixels many at a time (to compare).
    pub(in super::super) static NO_SPANS: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    /// Tests: the draws whose pixels were.
    pub(in super::super) static SPAN_DRAWS: core::cell::Cell<u32> = const { core::cell::Cell::new(0) };
}

impl FragmentProgram {
    /// Its shader for many pixels at a time, with this draw's uniforms;
    /// None when it does not run straight, takes derivatives, or has
    /// steps `Wide` does not take.
    pub(in super::super) fn wide(&self) -> Option<Wide> {
        #[cfg(test)]
        if NO_SPANS.with(core::cell::Cell::get) {
            return None;
        }
        if self.derivatives {
            return None;
        }
        let none = std::collections::HashMap::new();
        // (As the straight run was recorded: the uniforms, no texture.)
        let bound = Bound::new(&self.constants, &none, &self.units, &self.sampler_units);
        let wide = Wide::of(&self.linked.fragment.as_ref()?.shader, self.straight.as_ref()?, &bound);
        #[cfg(test)]
        if wide.is_some() {
            SPAN_DRAWS.with(|n| n.set(n.get() + 1));
        }
        wide
    }
}

/// A draw's blend, as its merge reads it.
#[derive(Clone, Copy)]
pub(in super::super) struct Mix {
    pub blend: raster::Blend,
    pub color: [f32; 4],
    /// The blend is `bands::PREMULTIPLIED`.
    pub premultiplied: bool,
}

/// The rows of a framebuffer a band draws into.
pub(in super::super) struct Rows<'c> {
    pub color: &'c mut [u32],
    pub width: usize,
    /// The row `color` starts with.
    pub first: i32,
}

/// Pixels waiting to be shaded together, and what shades and blends them.
pub(in super::super) struct Batch<'a> {
    wide: &'a Wide,
    bound: Bound<'a>,
    height: u32,
    mix: Mix,
    /// Where each input column's values come from.
    sources: Vec<(Source, usize)>,
    columns: Vec<Column>,
    used: usize,
    /// The pieces of rows waiting: where each starts in the framebuffer's
    /// rows, and its pixels.
    pieces: Vec<(usize, usize)>,
    weights: Weights,
    /// Fragments taken, and the 2x2 quads of their triangles they lie in.
    pub fragments: u64,
    pub quads: u64,
}

impl<'a> Batch<'a> {
    pub(in super::super) fn new(view: &QuadShading<'a>, wide: &'a Wide, mix: Mix) -> Batch<'a> {
        let sources = wide
            .inputs()
            .iter()
            // (Of a register's sources the last is the one it is left with.)
            .map(|&(register, c)| (view.inputs.iter().rev().find(|i| i.0 == register).map_or(Source::Zero, |i| i.1), c))
            .collect();
        Batch { wide, bound: view.bound(), height: view.height, mix, sources, columns: wide.columns(), used: 0, pieces: Vec::new(), weights: Weights::default(), fragments: 0, quads: 0 }
    }

    /// Draw the triangle `raster::triangle(setup, corners, provoking, ..)`
    /// does. Its last pixels may wait: `flush` after the last triangle.
    pub(in super::super) fn triangle(&mut self, setup: &raster::Setup, corners: [&raster::Vertex; 3], provoking: usize, rows: &mut Rows) {
        let spans = match Spans::of(setup, corners, provoking) {
            Covered::Nothing => return,
            Covered::Spans(spans) => spans,
            Covered::Other => {
                raster::triangle(setup, corners, provoking, &mut |f| self.fragment(f, rows));
                return;
            }
        };
        let (y0, y1) = spans.rows();
        // The quad columns of the row above, in the same pair of rows.
        let mut above = (0, 0);
        for y in y0..y1 {
            let (mut x, end) = spans.row(y);
            if y & 1 == 0 {
                above = (0, 0);
            }
            if x >= end {
                continue;
            }
            let columns = (x >> 1, ((end - 1) >> 1) + 1);
            let shared = (columns.1.min(above.1) - columns.0.max(above.0)).max(0);
            self.quads += (columns.1 - columns.0 - shared) as u64;
            above = columns;
            self.fragments += (end - x) as u64;
            while x < end {
                let n = ((end - x) as usize).min(WIDE - self.used);
                self.fill(&spans, x, y, n);
                self.piece(rows, x, y, n);
                x += n as i32;
            }
        }
    }

    /// `n` pixels of a row, from (x, y) on, into the input columns.
    fn fill(&mut self, spans: &Spans, x: i32, y: i32, n: usize) {
        spans.weigh(x, y, n, &mut self.weights);
        for (&(source, c), column) in self.sources.iter().zip(self.columns.iter_mut()) {
            let out = &mut column[self.used..self.used + n];
            match (source, c) {
                (Source::Values(at), c) => spans.value(at + c, &self.weights, out),
                (Source::FragCoord, 0) => {
                    for (k, slot) in out.iter_mut().enumerate() {
                        *slot = ((x + k as i32) as f32 + 0.5).to_bits();
                    }
                }
                (Source::FragCoord, 2) => {
                    for (slot, z) in out.iter_mut().zip(&self.weights.z) {
                        *slot = z.to_bits();
                    }
                }
                (Source::FragCoord, 3) => {
                    for (slot, w) in out.iter_mut().zip(&self.weights.inv_w) {
                        *slot = w.to_bits();
                    }
                }
                // The same all along a row.
                (source, c) => {
                    let f = raster::Fragment { x, y, z: 0.0, inv_w: 0.0, front: spans.front, values: &[], mask: 0, dz: [0.0; 2] };
                    out.fill(super::input_value(source, &f, self.height, c));
                }
            }
        }
    }

    /// A fragment on its own (a triangle `Spans` leaves to the rasterizer).
    fn fragment(&mut self, f: &raster::Fragment, rows: &mut Rows) {
        for (&(source, c), column) in self.sources.iter().zip(self.columns.iter_mut()) {
            column[self.used] = super::input_value(source, f, self.height, c);
        }
        self.fragments += 1;
        self.piece(rows, f.x, f.y, 1);
    }

    /// The `n` pixels just filled in are the ones from (x, y) on.
    fn piece(&mut self, rows: &mut Rows, x: i32, y: i32, n: usize) {
        self.pieces.push(((y - rows.first) as usize * rows.width + x as usize, n));
        self.used += n;
        if self.used == WIDE {
            self.flush(rows);
        }
    }

    /// Shade the pixels waiting and blend them, piece after piece.
    pub(in super::super) fn flush(&mut self, rows: &mut Rows) {
        if self.used == 0 {
            return;
        }
        let timer = profile::Timer::start(Counter::ShadeUs);
        self.wide.run(&mut self.columns, &self.bound, self.used);
        drop(timer);
        let _timer = profile::Timer::start(Counter::MergeUs);
        let shaded = self.wide.color().map(|c| &self.columns[c]);
        let mut from = 0;
        for &(at, n) in &self.pieces {
            merge(&self.mix, shaded.map(|c| &c[from..from + n]), &mut rows.color[at..at + n]);
            from += n;
        }
        self.pieces.clear();
        self.used = 0;
    }
}

/// Blend `shaded` (bits, by component) into the pixels `out`, as a band's
/// merge does each fragment (`blended`).
fn merge(mix: &Mix, shaded: [&[u32]; 4], out: &mut [u32]) {
    if mix.premultiplied {
        return premultiplied(shaded, out);
    }
    for (l, pixel) in out.iter_mut().enumerate() {
        let color = shaded.map(|c| f32::from_bits(c[l]).clamp(0.0, 1.0));
        *pixel = blended(&mix.blend, false, color, *pixel, mix.color);
    }
}

/// `blended` for `bands::PREMULTIPLIED`, a row at a time: the same sums,
/// written so that they become vector instructions (bytes divided, not
/// looked up; converted as signed numbers, which they fit).
pub(in super::super) fn premultiplied(shaded: [&[u32]; 4], out: &mut [u32]) {
    let n = out.len();
    let [r, g, b, a] = shaded.map(|c| &c[..n]);
    for l in 0..n {
        let source = |c: &[u32]| f32::from_bits(c[l]).clamp(0.0, 1.0);
        let below = |shift: u32| ((out[l] >> shift) & 0xFF) as i32 as f32 / 255.0;
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as i32 as u32;
        let (alpha, under) = (source(a), below(24));
        let rest = 1.0 - alpha;
        let red = byte(source(r) + below(16) * rest);
        let green = byte(source(g) + below(8) * rest);
        let blue = byte(source(b) + below(0) * rest);
        out[l] = byte(alpha * (1.0 - under) + under) << 24 | red << 16 | green << 8 | blue;
    }
}
