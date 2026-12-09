//! Proxy texture targets (OpenGL 2.1 section 3.8.1, #273): glTexImage
//! with GL_PROXY_TEXTURE_2D and the like asks whether an image would fit,
//! without making one. Nothing is uploaded and no texture changes: the
//! proxy keeps only the level's state (its size, border and internal
//! format), which glGetTexLevelParameter reads back; an image that can't
//! be supported zeroes all of it, with no error. A proxy glTexImage runs
//! at once, never compiled into a display list (section 5.4).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::api::{with_current, Args};
use super::context::{Context, GL_INVALID_ENUM, GL_INVALID_OPERATION, GL_INVALID_VALUE};
use super::textures::{
    GL_TEXTURE_1D, GL_TEXTURE_1D_ARRAY, GL_TEXTURE_2D, GL_TEXTURE_2D_ARRAY, GL_TEXTURE_2D_MULTISAMPLE, GL_TEXTURE_2D_MULTISAMPLE_ARRAY, GL_TEXTURE_3D,
    GL_TEXTURE_CUBE_MAP, GL_TEXTURE_RECTANGLE, MAX_SAMPLES,
};
use crate::win32::GuestMemory;

pub const GL_PROXY_TEXTURE_1D: u32 = 0x8063;
pub const GL_PROXY_TEXTURE_2D: u32 = 0x8064;
pub const GL_PROXY_TEXTURE_3D: u32 = 0x8070;
pub const GL_PROXY_TEXTURE_RECTANGLE: u32 = 0x84F7;
pub const GL_PROXY_TEXTURE_CUBE_MAP: u32 = 0x851B;
pub const GL_PROXY_TEXTURE_1D_ARRAY: u32 = 0x8C19;
pub const GL_PROXY_TEXTURE_2D_ARRAY: u32 = 0x8C1B;
pub const GL_PROXY_TEXTURE_2D_MULTISAMPLE: u32 = 0x9101;
pub const GL_PROXY_TEXTURE_2D_MULTISAMPLE_ARRAY: u32 = 0x9103;

/// GL_MAX_TEXTURE_SIZE (1D and 2D textures, and rectangles).
pub const MAX_TEXTURE_SIZE: u32 = 4096;
/// GL_MAX_3D_TEXTURE_SIZE.
pub const MAX_3D_TEXTURE_SIZE: u32 = 256;
/// GL_MAX_CUBE_MAP_TEXTURE_SIZE.
pub const MAX_CUBE_MAP_TEXTURE_SIZE: u32 = 4096;
/// GL_MAX_ARRAY_TEXTURE_LAYERS.
pub const MAX_ARRAY_TEXTURE_LAYERS: u32 = 256;

/// The texture target proxy target `proxy` stands for (None: not a proxy).
pub fn real_target(proxy: u32) -> Option<u32> {
    Some(match proxy {
        GL_PROXY_TEXTURE_1D => GL_TEXTURE_1D,
        GL_PROXY_TEXTURE_2D => GL_TEXTURE_2D,
        GL_PROXY_TEXTURE_3D => GL_TEXTURE_3D,
        GL_PROXY_TEXTURE_RECTANGLE => GL_TEXTURE_RECTANGLE,
        GL_PROXY_TEXTURE_CUBE_MAP => GL_TEXTURE_CUBE_MAP,
        GL_PROXY_TEXTURE_1D_ARRAY => GL_TEXTURE_1D_ARRAY,
        GL_PROXY_TEXTURE_2D_ARRAY => GL_TEXTURE_2D_ARRAY,
        GL_PROXY_TEXTURE_2D_MULTISAMPLE => GL_TEXTURE_2D_MULTISAMPLE,
        GL_PROXY_TEXTURE_2D_MULTISAMPLE_ARRAY => GL_TEXTURE_2D_MULTISAMPLE_ARRAY,
        _ => return None,
    })
}

/// A proxy's state of one level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProxyLevel {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub border: u32,
    pub internal: u32,
    pub samples: u32,
    pub fixed_samples: bool,
}

impl Default for ProxyLevel {
    /// A level no glTexImage has asked about: no image, and the internal
    /// format's initial value (1).
    fn default() -> Self {
        ProxyLevel { width: 0, height: 0, depth: 0, border: 0, internal: 1, samples: 0, fixed_samples: true }
    }
}

impl ProxyLevel {
    /// What an image that can't be supported leaves: all of it zero.
    const REJECTED: ProxyLevel = ProxyLevel { width: 0, height: 0, depth: 0, border: 0, internal: 0, samples: 0, fixed_samples: false };
}

/// The largest width, height and depth (or layers) a level of `target`
/// takes, borders aside.
fn limits(target: u32, level: u32) -> [u32; 3] {
    let at = |max: u32| max >> level.min(31);
    match target {
        GL_TEXTURE_1D => [at(MAX_TEXTURE_SIZE), 1, 1],
        GL_TEXTURE_3D => [at(MAX_3D_TEXTURE_SIZE); 3],
        GL_TEXTURE_CUBE_MAP => [at(MAX_CUBE_MAP_TEXTURE_SIZE), at(MAX_CUBE_MAP_TEXTURE_SIZE), 1],
        GL_TEXTURE_1D_ARRAY => [at(MAX_TEXTURE_SIZE), MAX_ARRAY_TEXTURE_LAYERS, 1],
        GL_TEXTURE_2D_ARRAY => [at(MAX_TEXTURE_SIZE), at(MAX_TEXTURE_SIZE), MAX_ARRAY_TEXTURE_LAYERS],
        GL_TEXTURE_2D_MULTISAMPLE_ARRAY => [MAX_TEXTURE_SIZE, MAX_TEXTURE_SIZE, MAX_ARRAY_TEXTURE_LAYERS],
        _ => [at(MAX_TEXTURE_SIZE), at(MAX_TEXTURE_SIZE), 1],
    }
}

/// The deepest level `target` has: log2 of its largest size.
fn max_level(target: u32) -> u32 {
    let max = match target {
        GL_TEXTURE_3D => MAX_3D_TEXTURE_SIZE,
        GL_TEXTURE_CUBE_MAP => MAX_CUBE_MAP_TEXTURE_SIZE,
        GL_TEXTURE_RECTANGLE | GL_TEXTURE_2D_MULTISAMPLE | GL_TEXTURE_2D_MULTISAMPLE_ARRAY => 1,
        _ => MAX_TEXTURE_SIZE,
    };
    max.ilog2()
}

/// The dimensions a target's images have (the others are 1).
fn dimensions(target: u32) -> usize {
    match target {
        GL_TEXTURE_1D => 1,
        GL_TEXTURE_3D | GL_TEXTURE_2D_ARRAY | GL_TEXTURE_2D_MULTISAMPLE_ARRAY => 3,
        _ => 2,
    }
}

impl Context {
    /// glTexImage1D/2D/3D with proxy target `proxy`: the errors a real
    /// target would raise for the same arguments, then the level's
    /// state, all zero if the image would not fit.
    pub fn proxy_image(&mut self, proxy: u32, level: i32, internal: u32, size: [i32; 3], border: i32) {
        let Some(target) = real_target(proxy) else {
            return self.set_error(GL_INVALID_ENUM);
        };
        if matches!(target, GL_TEXTURE_2D_MULTISAMPLE | GL_TEXTURE_2D_MULTISAMPLE_ARRAY) {
            return self.set_error(GL_INVALID_ENUM);
        }
        let (Ok(level), Ok(border)) = (u32::try_from(level), u32::try_from(border)) else {
            return self.set_error(GL_INVALID_VALUE);
        };
        // Only the targets of OpenGL 2.1 have borders.
        let bordered = matches!(target, GL_TEXTURE_1D | GL_TEXTURE_2D | GL_TEXTURE_3D | GL_TEXTURE_CUBE_MAP);
        if level > max_level(target) || border > 1 || (border != 0 && !bordered) {
            return self.set_error(GL_INVALID_VALUE);
        }
        let dims = dimensions(target);
        // A size counts its border on both sides (array layers have none).
        let mut inner = [0u32; 3];
        for (axis, &s) in size.iter().enumerate().take(dims) {
            let edge = 2 * border;
            match u32::try_from(s).ok().and_then(|s| s.checked_sub(edge)) {
                Some(s) => inner[axis] = s,
                None => return self.set_error(GL_INVALID_VALUE),
            }
        }
        if target == GL_TEXTURE_CUBE_MAP && size[0] != size[1] {
            return self.set_error(GL_INVALID_VALUE);
        }
        let fits = inner.iter().zip(limits(target, level)).take(dims).all(|(&s, max)| s <= max);
        let state = if fits {
            let size: [u32; 3] = core::array::from_fn(|axis| if axis < dims { size[axis] as u32 } else { 1 });
            ProxyLevel { width: size[0], height: size[1], depth: size[2], border, internal, samples: 0, fixed_samples: true }
        } else {
            ProxyLevel::REJECTED
        };
        self.proxies.insert((proxy, level), state);
    }

    /// glTexImage2DMultisample / glTexImage3DMultisample with a proxy
    /// target.
    pub fn proxy_multisample(&mut self, proxy: u32, samples: u32, internal: u32, size: [i32; 3], fixed: bool) {
        let target = real_target(proxy);
        if !matches!(target, Some(GL_TEXTURE_2D_MULTISAMPLE | GL_TEXTURE_2D_MULTISAMPLE_ARRAY)) {
            return self.set_error(GL_INVALID_ENUM);
        }
        let target = target.unwrap_or(0);
        if samples == 0 || size.iter().any(|&s| s < 0) {
            return self.set_error(GL_INVALID_VALUE);
        }
        let dims = dimensions(target);
        let size: [u32; 3] = core::array::from_fn(|axis| if axis < dims { size[axis] as u32 } else { 1 });
        if samples > MAX_SAMPLES {
            return self.set_error(GL_INVALID_OPERATION);
        }
        let fits = size.iter().zip(limits(target, 0)).all(|(&s, max)| s <= max);
        let state = if fits {
            let samples = super::textures::storage_samples(samples);
            ProxyLevel { width: size[0], height: size[1], depth: size[2], border: 0, internal, samples, fixed_samples: fixed }
        } else {
            ProxyLevel::REJECTED
        };
        self.proxies.insert((proxy, 0), state);
    }

    /// glGetTexLevelParameter of a proxy target's level (None: a name
    /// it doesn't have, an error).
    pub fn proxy_level_parameter(&mut self, proxy: u32, level: i32, pname: u32) -> Option<u32> {
        let Ok(level) = u32::try_from(level) else {
            self.set_error(GL_INVALID_VALUE);
            return None;
        };
        let state = self.proxies.get(&(proxy, level)).copied().unwrap_or_default();
        let has_image = state.width != 0 && state.height != 0;
        Some(match pname {
            0x1000 => state.width,         // GL_TEXTURE_WIDTH
            0x1001 => state.height,        // GL_TEXTURE_HEIGHT
            0x8071 => state.depth,         // GL_TEXTURE_DEPTH
            0x1003 => state.internal,      // GL_TEXTURE_INTERNAL_FORMAT
            0x1005 => state.border,        // GL_TEXTURE_BORDER
            0x805C..=0x805F => if has_image { 8 } else { 0 }, // GL_TEXTURE_RED_SIZE...
            0x9106 => state.samples,       // GL_TEXTURE_SAMPLES
            0x9107 => u32::from(state.fixed_samples), // GL_TEXTURE_FIXED_SAMPLE_LOCATIONS
            0x86A1 => 0,                   // GL_TEXTURE_COMPRESSED
            _ => {
                self.set_error(GL_INVALID_ENUM);
                return None;
            }
        })
    }
}

/// The calls with a proxy target: run here, at once (inside glNewList
/// too), and never as a command of the context. None: not such a call.
pub(super) fn call(ctx: &crate::win32::ApiContext, memory: &mut dyn GuestMemory, thread: u32, name: &str, a: &Args) -> Option<u64> {
    let target = a.u(0);
    real_target(target)?;
    match name {
        // (target, level, internal, width[, height[, depth]], border, format, type, pixels).
        "glTexImage1D" => with_current(ctx, thread, |c, _| c.proxy_image(target, a.i(1), a.u(2), [a.i(3), 1, 1], a.i(4))),
        "glTexImage2D" => with_current(ctx, thread, |c, _| c.proxy_image(target, a.i(1), a.u(2), [a.i(3), a.i(4), 1], a.i(5))),
        "glTexImage3D" => with_current(ctx, thread, |c, _| c.proxy_image(target, a.i(1), a.u(2), [a.i(3), a.i(4), a.i(5)], a.i(6))),
        // (target, samples, internal, width, height[, depth], fixed).
        "glTexImage2DMultisample" => with_current(ctx, thread, |c, _| c.proxy_multisample(target, a.u(1), a.u(2), [a.i(3), a.i(4), 1], a.u(5) & 0xFF != 0)),
        "glTexImage3DMultisample" => with_current(ctx, thread, |c, _| c.proxy_multisample(target, a.u(1), a.u(2), [a.i(3), a.i(4), a.i(5)], a.u(6) & 0xFF != 0)),
        "glGetTexLevelParameteriv" | "glGetTexLevelParameterfv" => {
            let (level, pname, out) = (a.i(1), a.u(2), a.u(3));
            if let Some(v) = with_current(ctx, thread, |c, _| c.proxy_level_parameter(target, level, pname)).flatten() {
                let bits = if name.ends_with("fv") { (v as f32).to_bits() } else { v };
                let _ = memory.write_u32(out, bits);
            }
            Some(())
        }
        _ => return None,
    };
    Some(0)
}
