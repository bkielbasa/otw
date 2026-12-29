//! A whole rectangle shaded in integers (`FragmentProgram::fill_rect`):
//! a video's frame, drawn as two triangles by a program that only mixes
//! its texels by constants (#161). Its rows are independent, so they are
//! shaded on several processors (`platform::parallel`, #164), and where a
//! row's samples all fall inside their textures it reads texels without
//! the addressing mode's checks.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::Mutex;

use super::{Bound, FragmentProgram, Source};
use crate::win32::{
    d3d11::dxbc::affine::{Linear, Term},
    raster::{self, texture::Address},
};

/// One sample: a texture read in integers, its coordinates stepped in
/// 32.32 fixed point.
struct RectSample<'t> {
    texels: &'t [u32],
    width: i32,
    height: i32,
    linear: bool,
    address: (Address, Address),
    border: u32,
    /// Texel x and y (less half a texel when filtered) as planes
    /// a + b·x + c·y over pixel centres.
    u: [f64; 3],
    v: [f64; 3],
    /// The components (shifts in ARGB) the colour uses.
    shifts: Vec<u32>,
}

impl RectSample<'_> {
    /// A texel through the addressing mode (the border outside).
    #[inline]
    fn texel(&self, x: i32, y: i32) -> u32 {
        match (raster::texture::address(x, self.width, self.address.0), raster::texture::address(y, self.height, self.address.1)) {
            (Some(x), Some(y)) => self.texels[(y * self.width + x) as usize],
            _ => self.border,
        }
    }

    /// A texel known to be inside the texture.
    #[inline(always)]
    fn inside(&self, x: i32, y: i32) -> u32 {
        self.texels[(y * self.width + x) as usize]
    }
}

/// A sample along one row: its coordinates at the row's first pixel and
/// their steps a pixel, 32.32; whether it reads one texel a pixel (no
/// filtering, or filtering whose weights stay 0 along the row); and the
/// pixels (from the row's first) whose reads all fall in the texture.
#[derive(Clone, Copy, Default)]
struct Walk {
    u: i64,
    du: i64,
    v: i64,
    dv: i64,
    one: bool,
    /// Filtered across x (y): it reads the texel after too (its weight
    /// is not 0 everywhere along the row).
    across_x: bool,
    across_y: bool,
    inside: (usize, usize),
}

const ONE: f64 = 4_294_967_296.0;
const UNIT: i64 = 1 << 32;
/// A coordinate this close to a whole texel (a 1024th) is taken as one:
/// filtered with 8-bit weights it reads the same.
const SNAP: i64 = 1 << 22;

/// Fixed-point scale of the colour's weights (2^12) and of a filtered
/// texel component (component · 256): a channel is their product, 2^20.
const WEIGHT_BITS: u32 = 12;
const CHANNEL_SHIFT: u32 = 20;

/// A channel of the colour: a constant and weights of texel components
/// (sample, shift in ARGB, weight), in fixed point.
#[derive(Default)]
struct Channel {
    constant: i64,
    terms: Vec<(usize, u32, i64)>,
}

/// The pixels `i` below `n` where `lo <= (start + i·step) >> 32 <= hi`:
/// a run, the value being monotonic in `i`.
pub(super) fn run_within(start: i64, step: i64, n: usize, lo: i64, hi: i64) -> (usize, usize) {
    let at = |i: usize| (start + i as i64 * step) >> 32;
    // The first pixel for which `holds` is true, when it holds from some
    // pixel on.
    let first = |holds: &dyn Fn(usize) -> bool| -> usize {
        let (mut a, mut b) = (0usize, n);
        while a < b {
            let m = (a + b) / 2;
            if holds(m) {
                b = m;
            } else {
                a = m + 1;
            }
        }
        a
    };
    if step >= 0 {
        let begin = first(&|i| at(i) >= lo);
        let end = first(&|i| at(i) > hi);
        (begin, end.max(begin))
    } else {
        let begin = first(&|i| at(i) <= hi);
        let end = first(&|i| at(i) < lo);
        (begin, end.max(begin))
    }
}

/// `value` moved to a whole texel when it is within `SNAP` of one.
fn snapped(value: i64) -> i64 {
    let whole = (value + UNIT / 2) & !(UNIT - 1);
    if (value - whole).abs() < SNAP {
        whole
    } else {
        value
    }
}

impl RectSample<'_> {
    /// Its walk along the row at `y` from `x` (pixel centres), `n` pixels.
    fn walk(&self, x: f64, y: f64, n: usize) -> Walk {
        let mut w = Walk {
            u: ((self.u[0] + self.u[1] * x + self.u[2] * y) * ONE) as i64,
            du: (self.u[1] * ONE) as i64,
            v: ((self.v[0] + self.v[1] * x + self.v[2] * y) * ONE) as i64,
            dv: (self.v[1] * ONE) as i64,
            ..Walk::default()
        };
        // A step a whole texel (or none) less what rounding left, over
        // the row less than SNAP: whole (a texture as large as the
        // rectangle, VLC's Y plane, is then read a texel a pixel).
        for (start, step) in [(&mut w.u, &mut w.du), (&mut w.v, &mut w.dv)] {
            let whole = snapped(*step);
            if whole != *step && (*step - whole).abs().saturating_mul(n as i64) < SNAP {
                *step = whole;
            }
            if *step & (UNIT - 1) == 0 {
                *start = snapped(*start);
            }
        }
        let whole = |start: i64, step: i64| start & (UNIT - 1) == 0 && step & (UNIT - 1) == 0;
        w.across_x = self.linear && !whole(w.u, w.du);
        w.across_y = self.linear && !whole(w.v, w.dv);
        w.one = !w.across_x && !w.across_y;
        // Reads at x and x + 1 (filtered across x), y and y + 1.
        let xs = run_within(w.u, w.du, n, 0, i64::from(self.width) - 1 - i64::from(w.across_x));
        let ys = run_within(w.v, w.dv, n, 0, i64::from(self.height) - 1 - i64::from(w.across_y));
        let begin = xs.0.max(ys.0);
        w.inside = (begin, xs.1.min(ys.1).max(begin));
        w
    }
}

impl FragmentProgram {
    /// Shade every pixel of `rect` (a rectangle two triangles tile, its
    /// values `plane(i)`: a + b·x + c·y at pixel centres) into `color`
    /// (`width` pixels a row, top row first) in integers: when the program
    /// is affine, its colour is its texels' alone, and its textures are
    /// plain 2D ones. A 1080p frame of VLC's interpreted took 2.9 s on
    /// the bare-metal kernel, whose code has no SSE: every float operation
    /// there is a call (#161). False, with nothing written, otherwise.
    pub(in crate::win32::opengl) fn fill_rect(&self, rect: raster::Rect, plane: &dyn Fn(usize) -> Option<[f64; 3]>, color: &mut [u32], width: u32) -> bool {
        // Only plain 2D textures at their base level (no sampler object,
        // no level of detail): the program is affine only then.
        let Some(affine) = self.affine.as_ref().filter(|_| self.plain) else { return false };
        if affine.samples() > 4 || rect.x0 >= rect.x1 || rect.y0 >= rect.y1 || rect.x0 < 0 || rect.y0 < 0 || (rect.y1 as u32) * width > color.len() as u32 || rect.x1 as u32 > width {
            return false;
        }
        let bound = Bound::new(&self.constants, &self.textures, &self.units, &self.sampler_units);
        let input_plane = |reg: u32, comp: u8| -> Option<[f64; 3]> {
            let source = self.inputs.iter().find(|(r, _)| *r == reg as usize).map_or(Source::Zero, |(_, s)| *s);
            match source {
                Source::Values(at) => plane(at + comp as usize),
                Source::FragCoord => match comp {
                    0 => Some([0.0, 1.0, 0.0]),
                    1 => Some([f64::from(self.height), 0.0, -1.0]),
                    _ => None,
                },
                Source::PointCoord => Some([[0.5, 0.5, 0.0, 0.0][comp as usize & 3], 0.0, 0.0]),
                Source::Zero => Some([0.0; 3]),
                Source::FrontFacing => None,
            }
        };
        let form_plane = |l: &Linear| -> Option<[f64; 3]> {
            let mut p = [f64::from(l.constant), 0.0, 0.0];
            for &(term, w) in &l.terms {
                let Term::Input(reg, comp) = term else { return None };
                let q = input_plane(reg, comp)?;
                for i in 0..3 {
                    p[i] += f64::from(w) * q[i];
                }
            }
            Some(p)
        };
        // The colour: per channel, a constant and weights of texel
        // components, in fixed point.
        let Some(out) = affine.output_form(0) else { return false };
        let mut channels: [Channel; 4] = Default::default();
        let shift_of = |comp: u8| [16u32, 8, 0, 24][comp as usize & 3];
        let mut used: Vec<Vec<u32>> = vec![Vec::new(); affine.samples()];
        for (channel, form) in channels.iter_mut().zip(&out) {
            channel.constant = (f64::from(form.constant) * 255.0 * f64::from(1u32 << CHANNEL_SHIFT)).round() as i64;
            for &(term, w) in &form.terms {
                let Term::Texel(n, comp) = term else { return false };
                let weight = (f64::from(w) * f64::from(1u32 << WEIGHT_BITS)).round() as i64;
                let shift = shift_of(comp);
                if !used[n].contains(&shift) {
                    used[n].push(shift);
                }
                channel.terms.push((n, shift, weight));
            }
        }
        let mut samples = Vec::new();
        for (form, shifts) in affine.sample_forms().iter().zip(used) {
            let Some(t) = bound.texture(form.texture) else { return false };
            // A bordered texture reads its border texels at the edges, a
            // swizzled one other channels.
            if t.is_swizzled() || t.depth.is_some() || t.base_level != 0 || t.border_of(0) > 0 || form.level.is_some_and(|l| l.round() != 0.0 && !t.levels.is_empty()) {
                return false;
            }
            let sampler = t.sampler();
            let (Some(u), Some(v)) = (form_plane(&form.coord[0]), form_plane(&form.coord[1])) else { return false };
            let half = if sampler.linear { 0.5 } else { 0.0 };
            let (w, h) = (f64::from(t.width), f64::from(t.height));
            if t.texels.len() < (t.width * t.height) as usize {
                return false;
            }
            samples.push(RectSample {
                texels: &t.texels,
                width: t.width as i32,
                height: t.height as i32,
                linear: sampler.linear,
                address: (sampler.address_u, sampler.address_v),
                border: raster::pack_argb(sampler.border),
                u: [u[0] * w - half, u[1] * w, u[2] * w],
                v: [v[0] * h - half, v[1] * h, v[2] * h],
                shifts,
            });
        }
        let shader = RectShader { samples, channels, x0: rect.x0, x1: rect.x1 };
        // Bands of rows, a few per processor (a band is a few
        // milliseconds of work: the bare-metal kernel's helpers give way
        // to the desktop between bands).
        let rows = (rect.y1 - rect.y0) as usize;
        let threads = crate::platform::parallel::threads();
        let band = if threads <= 1 { rows } else { rows.div_ceil(threads * 4).max(8) };
        let stride = width as usize;
        let area = &mut color[rect.y0 as usize * stride..rect.y1 as usize * stride];
        let bands: Vec<Mutex<Option<&mut [u32]>>> = area.chunks_mut(band * stride).map(|c| Mutex::new(Some(c))).collect();
        let _doing = std::doing("gl rectangle");
        #[cfg(test)]
        let threads_seen = Mutex::new(Vec::new());
        crate::platform::parallel::run(bands.len(), &|i| {
            let Some(rows) = bands[i].lock().unwrap_or_else(|p| p.into_inner()).take() else { return };
            let _doing = std::doing("gl rectangle");
            #[cfg(test)]
            {
                let mut seen = threads_seen.lock().unwrap();
                let me = ::std::thread::current().id();
                if !seen.contains(&me) {
                    seen.push(me);
                }
            }
            for (k, row) in rows.chunks_mut(stride).enumerate() {
                shader.row(rect.y0 + (i * band + k) as i32, row);
            }
        });
        #[cfg(test)]
        LAST_FILL.with(|f| f.set((bands.len(), threads_seen.lock().unwrap().len())));
        true
    }
}

#[cfg(test)]
thread_local! {
    /// The last `fill_rect` on this thread: its bands, and how many
    /// threads shaded them (tests).
    pub(in crate::win32::opengl) static LAST_FILL: core::cell::Cell<(usize, usize)> = const { core::cell::Cell::new((0, 0)) };
}

/// What `fill_rect` shades a row with.
struct RectShader<'t> {
    samples: Vec<RectSample<'t>>,
    channels: [Channel; 4],
    x0: i32,
    x1: i32,
}

impl RectShader<'_> {
    /// Shade the row at `py` (`row`: the framebuffer's whole row).
    fn row(&self, py: i32, row: &mut [u32]) {
        let n = (self.x1 - self.x0) as usize;
        let y = f64::from(py) + 0.5;
        let x = f64::from(self.x0) + 0.5;
        let mut walks = [Walk::default(); 4];
        let (mut begin, mut end) = (0, n);
        for (s, w) in self.samples.iter().zip(walks.iter_mut()) {
            *w = s.walk(x, y, n);
            begin = begin.max(w.inside.0);
            end = end.min(w.inside.1);
        }
        let end = end.max(begin);
        let pixels = &mut row[self.x0 as usize..self.x1 as usize];
        // The middle, where every read is inside its texture, without the
        // addressing mode; the edges through it.
        self.pixels::<false>(&walks, 0, &mut pixels[..begin]);
        self.pixels::<true>(&walks, begin, &mut pixels[begin..end]);
        self.pixels::<false>(&walks, end, &mut pixels[end..]);
    }

    /// Shade `out`, pixels `from`.. of the row.
    #[inline(always)]
    fn pixels<const INSIDE: bool>(&self, walks: &[Walk; 4], from: usize, out: &mut [u32]) {
        if out.is_empty() {
            return;
        }
        let mut at = [(0i64, 0i64); 4];
        for ((a, w), _) in at.iter_mut().zip(walks).zip(&self.samples) {
            *a = (w.u + from as i64 * w.du, w.v + from as i64 * w.dv);
        }
        // Filtered components of each sample, by ARGB shift.
        let mut texel = [[0i64; 32]; 4];
        for pixel in out {
            for (((s, w), a), out) in self.samples.iter().zip(walks).zip(at.iter_mut()).zip(texel.iter_mut()) {
                let (x0, y0) = ((a.0 >> 32) as i32, (a.1 >> 32) as i32);
                let read = |x: i32, y: i32| if INSIDE { s.inside(x, y) } else { s.texel(x, y) };
                if w.one {
                    let p = read(x0, y0);
                    for &shift in &s.shifts {
                        out[shift as usize] = i64::from((p >> shift) & 0xFF) << 8;
                    }
                } else {
                    let (fx, fy) = ((a.0 >> 24) & 0xFF, (a.1 >> 24) & 0xFF);
                    // A weight 0 along the row: that texel is not read
                    // (it may be past the edge).
                    let p = read(x0, y0);
                    let q = if w.across_x { read(x0 + 1, y0) } else { p };
                    let (r, t) = if w.across_y {
                        let r = read(x0, y0 + 1);
                        (r, if w.across_x { read(x0 + 1, y0 + 1) } else { r })
                    } else {
                        (p, q)
                    };
                    for &shift in &s.shifts {
                        let c = |v: u32| i64::from((v >> shift) & 0xFF);
                        let top = c(p) * (256 - fx) + c(q) * fx;
                        let bottom = c(r) * (256 - fx) + c(t) * fx;
                        out[shift as usize] = (top * (256 - fy) + bottom * fy) >> 8;
                    }
                }
                a.0 += w.du;
                a.1 += w.dv;
            }
            let channel = |c: &Channel| -> u32 {
                let mut sum = c.constant + (1 << (CHANNEL_SHIFT - 1));
                for &(n, shift, weight) in &c.terms {
                    sum += weight * texel[n][shift as usize];
                }
                (sum >> CHANNEL_SHIFT).clamp(0, 255) as u32
            };
            let ch = &self.channels;
            *pixel = channel(&ch[3]) << 24 | channel(&ch[0]) << 16 | channel(&ch[1]) << 8 | channel(&ch[2]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_within_bounds_rising_falling_or_flat() {
        let at = |x: f64| (x * ONE) as i64;
        // From -0.25, half a texel a pixel, 10 pixels: texels -1, 0, 0,
        // 1, 1 ... 4; inside 0..=3 from pixel 1 to pixel 8.
        assert_eq!(run_within(at(-0.25), at(0.5), 10, 0, 3), (1, 9));
        // Falling: from 4.5, -1 a pixel: 4, 3, 2, 1, 0, -1.
        assert_eq!(run_within(at(4.5), -at(1.0), 6, 0, 3), (1, 5));
        // Flat: all or nothing.
        assert_eq!(run_within(at(2.0), 0, 5, 0, 3), (0, 5));
        assert_eq!(run_within(at(7.0), 0, 5, 0, 3), (0, 0));
        // Entirely before or after the range.
        assert_eq!(run_within(at(-9.0), at(1.0), 5, 0, 3), (5, 5));
        assert_eq!(run_within(at(9.0), at(1.0), 5, 0, 3), (0, 0));
    }

    #[test]
    fn coordinates_near_a_whole_texel_are_whole() {
        assert_eq!(snapped(5 * UNIT - 3), 5 * UNIT);
        assert_eq!(snapped(5 * UNIT + 3), 5 * UNIT);
        assert_eq!(snapped(5 * UNIT + UNIT / 2), 5 * UNIT + UNIT / 2);
        assert_eq!(snapped(-UNIT - 1), -UNIT);
    }

    fn sample(texels: &[u32], width: i32, height: i32, linear: bool, u: [f64; 3], v: [f64; 3]) -> RectSample<'_> {
        RectSample { texels, width, height, linear, address: (Address::Clamp, Address::Clamp), border: 0, u, v, shifts: vec![16] }
    }

    #[test]
    fn a_texture_as_large_as_the_rectangle_is_read_a_texel_a_pixel() {
        // VLC's Y plane: 1920 texels for 1920 pixels, filtered; the planes
        // from floats are a hair off a whole texel a pixel.
        let texels = vec![0; 1920 * 2];
        let s = sample(&texels, 1920, 2, true, [-0.5, 1.000_000_000_1, 0.0], [-0.5, 0.0, 1.0]);
        let w = s.walk(0.5, 0.5, 1920);
        assert!(w.one, "one texel a pixel");
        assert_eq!((w.u, w.du, w.v, w.dv), (0, UNIT, 0, 0));
        assert_eq!(w.inside, (0, 1920));
        // Half as large (a chroma plane): filtered, its first and last
        // pixels reach past the edges.
        let s = sample(&texels, 960, 2, true, [-0.5, 0.5, 0.0], [-0.5, 0.0, 0.5]);
        let w = s.walk(0.5, 1.5, 1920);
        assert!(!w.one);
        assert_eq!(w.inside, (1, 1919));
    }

    #[test]
    fn edges_read_through_the_addressing_mode_and_the_middle_directly() {
        // A 4x1 texture stretched over 8 pixels, filtered and clamped:
        // the result is the same as reading every pixel through the
        // addressing mode.
        let texels: Vec<u32> = [0u32, 80, 160, 240].iter().map(|&l| 0xFF00_0000 | l << 16).collect();
        let s = sample(&texels, 4, 1, true, [-0.5, 0.5, 0.0], [-0.5, 0.0, 1.0]);
        let channels = [
            Channel { constant: 0, terms: vec![(0, 16, 1 << WEIGHT_BITS)] },
            Channel::default(),
            Channel::default(),
            Channel { constant: 255 << CHANNEL_SHIFT, terms: Vec::new() },
        ];
        let shader = RectShader { samples: vec![s], channels, x0: 0, x1: 8 };
        let mut row = [0u32; 8];
        shader.row(0, &mut row);
        let reds: Vec<u32> = row.iter().map(|p| p >> 16 & 0xFF).collect();
        // Clamped at both ends, a quarter and three quarters between.
        assert_eq!(reds, [0, 20, 60, 100, 140, 180, 220, 240]);
        let walk = shader.samples[0].walk(0.5, 0.5, 8);
        assert_eq!(walk.inside, (1, 7), "the first and last pixels reach outside");
    }
}
