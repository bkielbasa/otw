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
use crate::win32::raster::{
    self,
    texture::{sample_2d, Sampler},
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
        if is_integer_format(t.internal) || t.base_level != 0 || t.border_of(0) > 0 {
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
}
