//! A plain 2D texture's samples, resolved once a quad (#2054): egui's
//! programs sample their font atlas once a fragment, and each sample went
//! from the sampler slot to the unit, the texture by name in a hash map,
//! its parameters, its levels, borders, layers and formats before the
//! filter ran. For a texture whose sample at the base level, uncompared,
//! comes down to the 2D filter over its packed texels, `Plain` keeps
//! what that filter reads, so a sample is the filter alone; it computes
//! what `Texture::sample` does for it, step for step.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::{
    context::Texture,
    textures::{is_integer_format, Kind},
};
use crate::win32::{
    d3d11::dxbc::wide::{floors, WIDE},
    raster::{
        self,
        texture::{address, sample_2d, Address, Sampler},
    },
};

/// What sampling a plain 2D texture at its base level reads.
#[derive(Clone, Copy)]
pub(in super::super) struct Plain<'t> {
    width: u32,
    height: u32,
    texels: &'t [u32],
    sampler: Sampler,
    /// GL_TEXTURE_COMPARE_MODE is set: a shadow sampler's samples compare.
    pub(in super::super) compares: bool,
}

impl<'t> Plain<'t> {
    /// For `t`, when its samples without a level of detail are its base
    /// level filtered by its magnification filter over packed texels: a
    /// complete 2D texture of normalized colours (not floats, integers or
    /// depths), its base level 0, without a border or samples.
    pub(in super::super) fn of(t: &'t Texture) -> Option<Plain<'t>> {
        if t.width == 0 || t.height == 0 || t.kind() != Kind::D2 || t.floats.is_some() || t.depth.is_some() || t.samples > 0 {
            return None;
        }
        if is_integer_format(t.internal) || t.base_level != 0 || t.border_of(0) > 0 || t.is_swizzled() {
            return None;
        }
        let p = t.params();
        // `SamplerParams::levels` without a level of detail: the base
        // level, by the magnification filter.
        let (first, second, weight, linear) = p.levels(None, t.level_count());
        if (first, second) != (0, 0) || weight > 0.0 {
            return None;
        }
        let (width, height, texels) = t.level(0);
        if (texels.len() as u64) < u64::from(width) * u64::from(height) {
            return None;
        }
        Some(Plain { width, height, texels, sampler: p.sampler(linear), compares: p.compare_mode != 0 })
    }

    /// A sample at `coord` moved by `offset` texels (`Texture::sample`
    /// with no level of detail and no comparison).
    #[inline]
    pub(in super::super) fn sample(&self, coord: [f32; 4], offset: [i32; 3]) -> [f32; 4] {
        let (w, h, texels) = (self.width, self.height, self.texels);
        let mut u = coord[0];
        let mut v = coord[1];
        u += offset[0] as f32 / w as f32;
        v += offset[1] as f32 / h as f32;
        let read = |x: i32, y: i32| -> [f32; 4] { raster::unpack_argb(texels.get((y as u32 * w + x as u32) as usize).copied().unwrap_or(0)) };
        sample_2d(&self.sampler, w as i32, h as i32, u, v, &read)
    }

    /// `sample` for the first `n` pixels of `coord`, by component (#2140):
    /// one sample when they all ask for the same place (egui's fills all
    /// read its atlas's white texel), else the filter's steps done for all
    /// of them together, but the reading of the texels.
    pub(in super::super) fn sample_wide(&self, coord: &[[f32; WIDE]; 4], offset: [i32; 3], n: usize, out: &mut [[f32; WIDE]; 4]) {
        let n = n.min(WIDE);
        if n == 0 {
            return;
        }
        let (u, v) = (&coord[0], &coord[1]);
        let same = |c: &[f32; WIDE]| c[..n].iter().fold(0, |differ, x| differ | (x.to_bits() ^ c[0].to_bits())) == 0;
        if same(u) && same(v) {
            let texel = self.sample([u[0], v[0], 0.0, 0.0], offset);
            for (column, x) in out.iter_mut().zip(texel) {
                *column = [x; WIDE];
            }
            return;
        }
        let (w, h) = (self.width as i32, self.height as i32);
        // Texel coordinates less half a texel, and whether they are all
        // small numbers (`sample_2d` takes the others one by one).
        let (mut x, mut y) = ([0.0f32; WIDE], [0.0f32; WIDE]);
        let (du, dv) = (offset[0] as f32 / w as f32, offset[1] as f32 / h as f32);
        for l in 0..n {
            x[l] = (u[l] + du) * w as f32 - 0.5;
            y[l] = (v[l] + dv) * h as f32 - 0.5;
        }
        let near = x.iter().chain(&y).fold(true, |near, c| near & (c.abs() < 1_000_000.0));
        let bordered = self.sampler.address_u == Address::Border || self.sampler.address_v == Address::Border;
        if !self.sampler.linear || !near || bordered {
            for l in 0..n {
                let texel = self.sample([u[l], v[l], 0.0, 0.0], offset);
                for (column, x) in out.iter_mut().zip(texel) {
                    column[l] = x;
                }
            }
            return;
        }
        let (x0, y0) = (floors(&x), floors(&y));
        let mut texels = [[0u32; WIDE]; 4];
        let across = |x: i32| address(x, w, self.sampler.address_u).unwrap_or(0) as usize;
        let down = |y: i32| address(y, h, self.sampler.address_v).unwrap_or(0) as usize * w as usize;
        for l in 0..n {
            let (left, top) = (x0[l] as i32, y0[l] as i32);
            let (a, b, top, bottom) = (across(left), across(left + 1), down(top), down(top + 1));
            for (tap, at) in texels.iter_mut().zip([top + a, top + b, bottom + a, bottom + b]) {
                tap[l] = self.texels.get(at).copied().unwrap_or(0);
            }
        }
        // `unpack_argb`'s channels: red, green, blue, alpha.
        for (column, shift) in out.iter_mut().zip([16, 8, 0, 24]) {
            let [a, b, c, d] = texels.each_ref().map(|tap| tap.map(|t| ((t >> shift) & 0xFF) as i32 as f32 / 255.0));
            for l in 0..WIDE {
                let (fx, fy) = (x[l] - x0[l], y[l] - y0[l]);
                let top = a[l] + (b[l] - a[l]) * fx;
                let bottom = c[l] + (d[l] - c[l]) * fx;
                column[l] = top + (bottom - top) * fy;
            }
        }
    }
}
