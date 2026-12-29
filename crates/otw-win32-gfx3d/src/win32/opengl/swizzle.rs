//! GL_TEXTURE_SWIZZLE_R, _G, _B, _A and _RGBA (OpenGL 3.3,
//! ARB_texture_swizzle): which of a texel's channels, or 0 or 1, each
//! channel of what a shader or the fixed function samples is (#2857).
//! Godot's glyphs are two-channel textures read as luminance and alpha.
//!
//! It is applied to the filtered sample (the border's colour with it),
//! to a fetched texel and to the channel a gather names. The texture an
//! unbound or incomplete unit stands for, (0, 0, 0, 1), has none.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::Texture;
use super::textures::is_integer_format;

const GL_TEXTURE_SWIZZLE_R: u32 = 0x8E42;
const GL_TEXTURE_SWIZZLE_A: u32 = 0x8E45;
pub const GL_TEXTURE_SWIZZLE_RGBA: u32 = 0x8E46;
const GL_ZERO: u32 = 0;
const GL_ONE: u32 = 1;
const GL_RED: u32 = 0x1903;
const GL_ALPHA: u32 = 0x1906;

/// What each sampled channel is: GL_RED to GL_ALPHA, GL_ZERO or GL_ONE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Swizzle([u32; 4]);

/// Every channel its own.
pub const NONE: Swizzle = Swizzle([GL_RED, GL_RED + 1, GL_RED + 2, GL_ALPHA]);

impl Swizzle {
    /// `texel` by it; `one` is GL_ONE's value in the texel's type.
    fn of<T: Copy + Default>(self, texel: [T; 4], one: T) -> [T; 4] {
        self.0.map(|from| match from {
            GL_ZERO => T::default(),
            GL_ONE => one,
            channel => texel[(channel - GL_RED) as usize & 3],
        })
    }
}

impl Texture {
    pub fn is_swizzled(&self) -> bool {
        self.swizzle != NONE
    }

    /// glTexParameter of the swizzle, `values` its enums; false for one
    /// that names no channel (GL_INVALID_ENUM, nothing changed). Another
    /// parameter is not looked at.
    pub fn set_swizzle(&mut self, pname: u32, values: [f32; 4]) -> bool {
        let known = |v: f32| Some(v as u32).filter(|v| matches!(*v, GL_ZERO | GL_ONE | GL_RED..=GL_ALPHA));
        match pname {
            GL_TEXTURE_SWIZZLE_R..=GL_TEXTURE_SWIZZLE_A => {
                let Some(from) = known(values[0]) else { return false };
                self.swizzle.0[(pname - GL_TEXTURE_SWIZZLE_R) as usize] = from;
            }
            GL_TEXTURE_SWIZZLE_RGBA => {
                let [Some(r), Some(g), Some(b), Some(a)] = values.map(known) else { return false };
                self.swizzle = Swizzle([r, g, b, a]);
            }
            _ => {}
        }
        true
    }

    /// glGetTexParameter of the swizzle; None for another parameter.
    pub fn swizzle_values(&self, pname: u32) -> Option<Vec<f32>> {
        let values = self.swizzle.0.map(|v| v as f32);
        match pname {
            GL_TEXTURE_SWIZZLE_R..=GL_TEXTURE_SWIZZLE_A => Some(vec![values[(pname - GL_TEXTURE_SWIZZLE_R) as usize]]),
            GL_TEXTURE_SWIZZLE_RGBA => Some(values.to_vec()),
            _ => None,
        }
    }

    /// A sample as the swizzle gives it (an integer texture's channels
    /// are their integers' bits, and its GL_ONE the integer 1).
    pub(super) fn swizzled(&self, sample: [f32; 4]) -> [f32; 4] {
        if !self.is_swizzled() {
            return sample;
        }
        self.swizzle.of(sample, f32::from_bits(self.one_bits()))
    }

    /// A fetched texel's bits as the swizzle gives them.
    pub(super) fn swizzled_bits(&self, texel: [u32; 4]) -> [u32; 4] {
        self.swizzle.of(texel, self.one_bits())
    }

    /// The texel channel a gather of `channel` reads, or the value all
    /// four texels have there.
    pub(super) fn gathered_channel(&self, channel: u32) -> Result<u32, f32> {
        match self.swizzle.0[channel as usize & 3] {
            GL_ZERO => Err(0.0),
            GL_ONE => Err(f32::from_bits(self.one_bits())),
            from => Ok(from - GL_RED),
        }
    }

    fn one_bits(&self) -> u32 {
        if is_integer_format(self.internal) { 1 } else { 1.0f32.to_bits() }
    }
}
