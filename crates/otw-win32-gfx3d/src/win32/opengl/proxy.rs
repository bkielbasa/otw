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
    GL_TEXTURE_CUBE_MAP, GL_TEXTURE_CUBE_MAP_POSITIVE_X, GL_TEXTURE_RECTANGLE, MAX_SAMPLES,
};
use crate::win32::{GuestMemory, GuestMemoryAt};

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
/// 8192 is what wgpu (Rust egui apps) requires at least.
pub const MAX_TEXTURE_SIZE: u32 = 8192;
/// GL_MAX_RENDERBUFFER_SIZE and each of GL_MAX_VIEWPORT_DIMS.
pub const MAX_RENDERBUFFER_SIZE: u32 = 8192;
/// GL_MAX_3D_TEXTURE_SIZE.
pub const MAX_3D_TEXTURE_SIZE: u32 = 256;
/// GL_MAX_CUBE_MAP_TEXTURE_SIZE.
pub const MAX_CUBE_MAP_TEXTURE_SIZE: u32 = 8192;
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

/// What glTexImage's arguments make of a level (`check_image`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Image {
    pub level: u32,
    pub border: u32,
    /// Width, height and depth as given, borders in (1 past the target's
    /// dimensions).
    pub size: [u32; 3],
    /// Whether each size, borders aside, is at most the largest the
    /// target takes at that level.
    pub fits: bool,
}

/// glTexImage1D/2D/3D's arguments for an image of `target` (a cube
/// map's faces as GL_TEXTURE_CUBE_MAP) as OpenGL 2.1 section 3.8.1
/// checks them: Err the error they are (GL_INVALID_VALUE for a negative
/// or too deep level, a border other than 0 or 1, a size negative or
/// smaller than its two borders, a cube map face that isn't square);
/// else the image, and whether it fits.
pub fn check_image(target: u32, level: i32, size: [i32; 3], border: i32) -> Result<Image, u32> {
    let (Ok(level), Ok(border)) = (u32::try_from(level), u32::try_from(border)) else {
        return Err(GL_INVALID_VALUE);
    };
    // Only the targets of OpenGL 2.1 have borders.
    let bordered = matches!(target, GL_TEXTURE_1D | GL_TEXTURE_2D | GL_TEXTURE_3D | GL_TEXTURE_CUBE_MAP);
    if level > max_level(target) || border > 1 || (border != 0 && !bordered) {
        return Err(GL_INVALID_VALUE);
    }
    let dims = dimensions(target);
    // A size counts its border on both sides (array layers have none,
    // their targets no border).
    let mut inner = [0u32; 3];
    for (axis, &s) in size.iter().enumerate().take(dims) {
        match u32::try_from(s).ok().and_then(|s| s.checked_sub(2 * border)) {
            Some(s) => inner[axis] = s,
            None => return Err(GL_INVALID_VALUE),
        }
    }
    if target == GL_TEXTURE_CUBE_MAP && size[0] != size[1] {
        return Err(GL_INVALID_VALUE);
    }
    let fits = inner.iter().zip(limits(target, level)).take(dims).all(|(&s, max)| s <= max);
    let size = core::array::from_fn(|axis| if axis < dims { size[axis] as u32 } else { 1 });
    Ok(Image { level, border, size, fits })
}

/// The error a glTexImage1D/2D/3D (`dims`) of a real target raises, if
/// any: GL_INVALID_ENUM for a target that call makes no images of, then
/// `check_image`'s, and GL_INVALID_VALUE for an image that doesn't fit
/// (past GL_MAX_TEXTURE_SIZE and the like), where a proxy would only
/// record that it doesn't.
pub fn tex_image_error(dims: usize, target: u32, level: i32, size: [i32; 3], border: i32) -> Option<u32> {
    let face = target.wrapping_sub(GL_TEXTURE_CUBE_MAP_POSITIVE_X) < 6;
    let target = match (dims, target) {
        (1, GL_TEXTURE_1D) | (2, GL_TEXTURE_2D | GL_TEXTURE_RECTANGLE | GL_TEXTURE_1D_ARRAY) | (3, GL_TEXTURE_3D | GL_TEXTURE_2D_ARRAY) => target,
        (2, _) if face => GL_TEXTURE_CUBE_MAP,
        _ => return Some(GL_INVALID_ENUM),
    };
    match check_image(target, level, size, border) {
        Ok(image) if image.fits => None,
        Ok(_) => Some(GL_INVALID_VALUE),
        Err(error) => Some(error),
    }
}

/// glGetTexLevelParameter's target and level (OpenGL 2.1 section
/// 6.1.3): Err GL_INVALID_ENUM for a target with no levels of its own
/// (GL_TEXTURE_CUBE_MAP itself among them: its faces have), or
/// GL_INVALID_VALUE for a negative level or one past log2 of the
/// target's largest size; else the level.
pub fn check_level_query(target: u32, level: i32) -> Result<u32, u32> {
    let face = target.wrapping_sub(GL_TEXTURE_CUBE_MAP_POSITIVE_X) < 6;
    let target = match target {
        GL_TEXTURE_1D | GL_TEXTURE_2D | GL_TEXTURE_3D | GL_TEXTURE_RECTANGLE | GL_TEXTURE_1D_ARRAY | GL_TEXTURE_2D_ARRAY | GL_TEXTURE_2D_MULTISAMPLE
        | GL_TEXTURE_2D_MULTISAMPLE_ARRAY => target,
        _ if face => GL_TEXTURE_CUBE_MAP,
        _ => real_target(target).ok_or(GL_INVALID_ENUM)?,
    };
    match u32::try_from(level) {
        Ok(level) if level <= max_level(target) => Ok(level),
        _ => Err(GL_INVALID_VALUE),
    }
}

/// The bits glGetTexLevelParameter gives for component size `pname`
/// (GL_TEXTURE_RED_SIZE ... GL_TEXTURE_ALPHA_SIZE,
/// GL_TEXTURE_LUMINANCE_SIZE, GL_TEXTURE_INTENSITY_SIZE,
/// GL_TEXTURE_DEPTH_SIZE, GL_TEXTURE_STENCIL_SIZE) of an image of
/// internal format `internal`: 0 for a component its base format
/// hasn't (OpenGL 2.1 table 3.15), a sized format's own resolution
/// (table 3.16), 8 for an unsized color component and 24 for an
/// unsized depth. None: `pname` is no component size.
pub fn component_size(internal: u32, pname: u32) -> Option<u32> {
    let slot = match pname {
        0x805C..=0x805F => pname - 0x805C, // GL_TEXTURE_RED/GREEN/BLUE/ALPHA_SIZE
        0x8060 => 4,                       // GL_TEXTURE_LUMINANCE_SIZE
        0x8061 => 5,                       // GL_TEXTURE_INTENSITY_SIZE
        0x884A => 6,                       // GL_TEXTURE_DEPTH_SIZE
        0x88F1 => 7,                       // GL_TEXTURE_STENCIL_SIZE
        _ => return None,
    };
    Some(u32::from(component_sizes(internal)[slot as usize]))
}

/// Bytes of one 4x4 block of a compressed internal format OTW takes
/// (S3TC/DXT, its sRGB forms, RGTC, BPTC); None: not compressed (the
/// generic GL_COMPRESSED_* formats among them: OTW keeps those as they
/// come, uncompressed).
pub fn compressed_block_bytes(internal: u32) -> Option<u32> {
    let (format, _) = super::textures::compressed_format(internal)?;
    use crate::win32::d3d11::bc::*;
    Some(if matches!(format, BC1_UNORM | BC1_UNORM_SRGB | BC4_UNORM | BC4_SNORM) { 8 } else { 16 })
}

/// glGetTexLevelParameter's GL_TEXTURE_COMPRESSED_IMAGE_SIZE of a
/// `width` x `height` x `depth` image of compressed format `internal`:
/// its blocks' bytes (a partial block counts whole). None: the format is
/// not compressed (GL_INVALID_OPERATION).
pub fn compressed_image_size(internal: u32, width: u32, height: u32, depth: u32) -> Option<u32> {
    let block = compressed_block_bytes(internal)?;
    Some(width.div_ceil(4) * height.div_ceil(4) * depth.max(1) * block)
}

/// Red, green, blue, alpha, luminance, intensity, depth and stencil
/// bits of an internal format.
pub fn component_sizes(internal: u32) -> [u8; 8] {
    const fn rgba(r: u8, g: u8, b: u8, a: u8) -> [u8; 8] {
        [r, g, b, a, 0, 0, 0, 0]
    }
    const fn la(l: u8, a: u8) -> [u8; 8] {
        [0, 0, 0, a, l, 0, 0, 0]
    }
    const fn intensity(i: u8) -> [u8; 8] {
        [0, 0, 0, 0, 0, i, 0, 0]
    }
    const fn depth(d: u8, s: u8) -> [u8; 8] {
        [0, 0, 0, 0, 0, 0, d, s]
    }
    match internal {
        // Unsized base formats (1 to 4: OpenGL 1.0's component counts).
        1 | 0x1909 => la(8, 0),         // GL_LUMINANCE
        2 | 0x190A => la(8, 8),         // GL_LUMINANCE_ALPHA
        3 | 0x1907 => rgba(8, 8, 8, 0), // GL_RGB
        0x1906 => la(0, 8),             // GL_ALPHA
        0x8049 => intensity(8),         // GL_INTENSITY
        0x1903 => rgba(8, 0, 0, 0),     // GL_RED
        0x8227 => rgba(8, 8, 0, 0),     // GL_RG
        0x1902 => depth(24, 0),         // GL_DEPTH_COMPONENT
        0x84F9 => depth(24, 8),         // GL_DEPTH_STENCIL
        // GL_ALPHA4/8/12/16, GL_LUMINANCE4/8/12/16.
        0x803B => la(0, 4),
        0x803C => la(0, 8),
        0x803D => la(0, 12),
        0x803E => la(0, 16),
        0x803F => la(4, 0),
        0x8040 => la(8, 0),
        0x8041 => la(12, 0),
        0x8042 => la(16, 0),
        // GL_LUMINANCE4_ALPHA4 ... GL_LUMINANCE16_ALPHA16.
        0x8043 => la(4, 4),
        0x8044 => la(6, 2),
        0x8045 => la(8, 8),
        0x8046 => la(12, 4),
        0x8047 => la(12, 12),
        0x8048 => la(16, 16),
        // GL_INTENSITY4/8/12/16.
        0x804A => intensity(4),
        0x804B => intensity(8),
        0x804C => intensity(12),
        0x804D => intensity(16),
        0x2A10 => rgba(3, 3, 2, 0), // GL_R3_G3_B2
        0x804F => rgba(4, 4, 4, 0), // GL_RGB4
        0x8050 => rgba(5, 5, 5, 0), // GL_RGB5
        0x8D62 => rgba(5, 6, 5, 0), // GL_RGB565
        // GL_RGB8, GL_SRGB, GL_SRGB8, GL_RGB8_SNORM, GL_RGB8UI, GL_RGB8I.
        0x8051 | 0x8C40 | 0x8C41 | 0x8F96 | 0x8D7D | 0x8D8F => rgba(8, 8, 8, 0),
        0x8052 => rgba(10, 10, 10, 0), // GL_RGB10
        0x8053 => rgba(12, 12, 12, 0), // GL_RGB12
        // GL_RGB16, GL_RGB16F, GL_RGB16_SNORM, GL_RGB16UI, GL_RGB16I.
        0x8054 | 0x881B | 0x8F9A | 0x8D77 | 0x8D89 => rgba(16, 16, 16, 0),
        0x8815 | 0x8D71 | 0x8D83 => rgba(32, 32, 32, 0), // GL_RGB32F, GL_RGB32UI, GL_RGB32I
        0x8C3A => rgba(11, 11, 10, 0),                   // GL_R11F_G11F_B10F
        0x8C3D => rgba(9, 9, 9, 0),                      // GL_RGB9_E5
        0x8055 => rgba(2, 2, 2, 2),                      // GL_RGBA2
        0x8056 => rgba(4, 4, 4, 4),                      // GL_RGBA4
        0x8057 => rgba(5, 5, 5, 1),                      // GL_RGB5_A1
        0x8059 | 0x906F => rgba(10, 10, 10, 2),          // GL_RGB10_A2, GL_RGB10_A2UI
        0x805A => rgba(12, 12, 12, 12),                  // GL_RGBA12
        // GL_RGBA16, GL_RGBA16F, GL_RGBA16_SNORM, GL_RGBA16UI, GL_RGBA16I.
        0x805B | 0x881A | 0x8F9B | 0x8D76 | 0x8D88 => rgba(16, 16, 16, 16),
        0x8814 | 0x8D70 | 0x8D82 => rgba(32, 32, 32, 32), // GL_RGBA32F, GL_RGBA32UI, GL_RGBA32I
        // GL_R8, GL_R8_SNORM, GL_R8I, GL_R8UI, and the same of 16 and 32
        // bits (GL_R16F, GL_R32F among them); GL_RG the same.
        0x8229 | 0x8F94 | 0x8231 | 0x8232 => rgba(8, 0, 0, 0),
        0x822A | 0x8F98 | 0x822D | 0x8233 | 0x8234 => rgba(16, 0, 0, 0),
        0x822E | 0x8235 | 0x8236 => rgba(32, 0, 0, 0),
        0x822B | 0x8F95 | 0x8237 | 0x8238 => rgba(8, 8, 0, 0),
        0x822C | 0x8F99 | 0x822F | 0x8239 | 0x823A => rgba(16, 16, 0, 0),
        0x8230 | 0x823B | 0x823C => rgba(32, 32, 0, 0),
        // GL_SLUMINANCE(8)_ALPHA(8), GL_SLUMINANCE(8).
        0x8C44 | 0x8C45 => la(8, 8),
        0x8C46 | 0x8C47 => la(8, 0),
        0x81A5 => depth(16, 0),          // GL_DEPTH_COMPONENT16
        0x81A6 => depth(24, 0),          // GL_DEPTH_COMPONENT24
        0x81A7 | 0x8CAC => depth(32, 0), // GL_DEPTH_COMPONENT32(F)
        0x88F0 => depth(24, 8),          // GL_DEPTH24_STENCIL8
        0x8CAD => depth(32, 8),          // GL_DEPTH32F_STENCIL8
        // Compressed formats, by their base format (kept as 8 bits a
        // component once decoded): S3TC DXT1 RGB, GL_COMPRESSED_RGB,
        // GL_COMPRESSED_SRGB, S3TC sRGB DXT1; generic alpha, luminance,
        // luminance-alpha, intensity; red and RG (RGTC too).
        0x83F0 | 0x84ED | 0x8C48 | 0x8C4C => rgba(8, 8, 8, 0),
        0x84E9 => la(0, 8),
        0x84EA => la(8, 0),
        0x84EB => la(8, 8),
        0x84EC => intensity(8),
        0x8225 | 0x8DBB | 0x8DBC => rgba(8, 0, 0, 0),
        0x8226 | 0x8DBD | 0x8DBE => rgba(8, 8, 0, 0),
        // GL_RGBA, 4, GL_RGBA8, the sRGB alpha formats, and the rest:
        // red, green, blue and alpha of 8 bits, as OTW keeps them.
        _ => rgba(8, 8, 8, 8),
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
        let image = match check_image(target, level, size, border) {
            Ok(image) => image,
            Err(error) => return self.set_error(error),
        };
        let state = if image.fits {
            let [width, height, depth] = image.size;
            ProxyLevel { width, height, depth, border: image.border, internal, samples: 0, fixed_samples: true }
        } else {
            ProxyLevel::REJECTED
        };
        self.proxies.insert((proxy, image.level), state);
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
        let level = match check_level_query(proxy, level) {
            Ok(level) => level,
            Err(error) => {
                self.set_error(error);
                return None;
            }
        };
        let state = self.proxies.get(&(proxy, level)).copied().unwrap_or_default();
        let has_image = state.width != 0 && state.height != 0;
        Some(match pname {
            0x1000 => state.width,         // GL_TEXTURE_WIDTH
            0x1001 => state.height,        // GL_TEXTURE_HEIGHT
            0x8071 => state.depth,         // GL_TEXTURE_DEPTH
            0x1003 => state.internal,      // GL_TEXTURE_INTERNAL_FORMAT
            0x1005 => state.border,        // GL_TEXTURE_BORDER
            0x9106 => state.samples,       // GL_TEXTURE_SAMPLES
            0x9107 => u32::from(state.fixed_samples), // GL_TEXTURE_FIXED_SAMPLE_LOCATIONS
            0x86A1 => u32::from(has_image && compressed_block_bytes(state.internal).is_some()), // GL_TEXTURE_COMPRESSED
            // GL_TEXTURE_COMPRESSED_IMAGE_SIZE: no proxy has one (section 6.1.3).
            0x86A0 => {
                self.set_error(GL_INVALID_OPERATION);
                return None;
            }
            _ => match component_size(state.internal, pname) {
                Some(bits) => bits * u32::from(has_image),
                None => {
                    self.set_error(GL_INVALID_ENUM);
                    return None;
                }
            },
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
            let (level, pname, out) = (a.i(1), a.u(2), a.p(3));
            if let Some(v) = with_current(ctx, thread, |c, _| c.proxy_level_parameter(target, level, pname)).flatten() {
                let bits = if name.ends_with("fv") { (v as f32).to_bits() } else { v };
                let _ = memory.write_u32_at(out, bits);
            }
            Some(())
        }
        _ => return None,
    };
    Some(0)
}
