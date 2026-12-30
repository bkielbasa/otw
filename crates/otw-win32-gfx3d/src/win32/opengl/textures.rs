//! Textures past a 2D picture of bytes: the targets (1D, 3D, cube maps,
//! 1D and 2D arrays, rectangles), float and integer texels, block-
//! compressed uploads, sampler objects, and sampling with a level of
//! detail: which mip level a sample reads (from screen-space derivatives,
//! as Direct3D's sampler does, `raster::texture::implicit_lod`) and how
//! it filters it.
//!
//! A texture keeps each level's texels as one array: its layers (a 3D
//! texture's slices, an array's layers, a cube map's six faces) after
//! each other, each bottom row first. Float and integer formats keep a
//! float copy of each level (`floats`), which samplers read; the bytes
//! beside it are what the rest of the context (pictures, video) reads.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::{Texture, GL_LINEAR};
use crate::win32::raster::{
    self,
    texture::{cube_face, gather_2d, implicit_lod, sample_2d, Address, Sampler},
};

pub const GL_TEXTURE_1D: u32 = 0x0DE0;
pub const GL_TEXTURE_2D: u32 = 0x0DE1;
pub const GL_TEXTURE_3D: u32 = 0x806F;
pub const GL_TEXTURE_RECTANGLE: u32 = 0x84F5;
pub const GL_TEXTURE_CUBE_MAP: u32 = 0x8513;
pub const GL_TEXTURE_CUBE_MAP_POSITIVE_X: u32 = 0x8515;
pub const GL_TEXTURE_1D_ARRAY: u32 = 0x8C18;
pub const GL_TEXTURE_2D_ARRAY: u32 = 0x8C1A;
pub const GL_TEXTURE_2D_MULTISAMPLE: u32 = 0x9100;
pub const GL_TEXTURE_2D_MULTISAMPLE_ARRAY: u32 = 0x9102;
/// GL_MAX_SAMPLES, GL_MAX_COLOR_TEXTURE_SAMPLES...: what a multisample
/// texture or renderbuffer may ask for (each keeps one).
pub const MAX_SAMPLES: u32 = 4;

const GL_NEAREST: u32 = 0x2600;
const GL_NEAREST_MIPMAP_NEAREST: u32 = 0x2700;
const GL_LINEAR_MIPMAP_NEAREST: u32 = 0x2701;
const GL_NEAREST_MIPMAP_LINEAR: u32 = 0x2702;
const GL_LINEAR_MIPMAP_LINEAR: u32 = 0x2703;

/// The binding point a texture target uses (a cube map's faces bind as
/// the cube map).
pub fn binding_target(target: u32) -> u32 {
    if (GL_TEXTURE_CUBE_MAP_POSITIVE_X..GL_TEXTURE_CUBE_MAP_POSITIVE_X + 6).contains(&target) {
        GL_TEXTURE_CUBE_MAP
    } else {
        target
    }
}

/// The samples a multisample buffer asked for `samples` gets: the
/// rasterizer's patterns are of 1, 2 and 4 (a driver may give more than
/// asked).
pub fn storage_samples(samples: u32) -> u32 {
    match samples {
        0 | 1 => 1,
        2 => 2,
        _ => 4,
    }
}

/// Levels a texture may have: a level past 31 is no texel wide.
pub const LEVELS: usize = 32;

/// The most texels a multisample texture's samples take in all: 32 Mi.
pub const MULTISAMPLE_TEXELS_LARGEST: usize = 32 << 20;

/// glTexImage2DMultisample and glTexImage3DMultisample (`layers` 0):
/// the texture's storage of each sample, zeroed. The error it
/// raises, if any.
pub fn multisample_upload(texture: &mut Texture, target: u32, samples: u32, internal: u32, size: [u32; 3], fixed: bool) -> Result<(), u32> {
    use super::context::{GL_INVALID_OPERATION, GL_INVALID_VALUE, GL_OUT_OF_MEMORY};
    use super::proxy::{MAX_ARRAY_TEXTURE_LAYERS, MAX_TEXTURE_SIZE};
    // (The advertised limits: 16384 x 16384 x 2048 layers was asked of the
    // heap, its texel count wrapping in u32, #351.)
    if samples == 0 || size[0] == 0 || size[1] == 0 || size[0] > MAX_TEXTURE_SIZE || size[1] > MAX_TEXTURE_SIZE || size[2] > MAX_ARRAY_TEXTURE_LAYERS {
        return Err(GL_INVALID_VALUE);
    }
    if samples > MAX_SAMPLES {
        return Err(GL_INVALID_OPERATION);
    }
    let samples = storage_samples(samples);
    let layers = if target == GL_TEXTURE_2D_MULTISAMPLE_ARRAY { size[2].max(1) } else { 1 };
    let n = size[0] as usize * size[1] as usize * layers as usize;
    if n * samples as usize > MULTISAMPLE_TEXELS_LARGEST {
        return Err(GL_OUT_OF_MEMORY);
    }
    let up = TexUpload { target, level: 0, internal, size: [size[0], size[1], layers], offset: None, texels: vec![0; n], floats: None, border: 0, stencil: None };
    texture.levels.clear();
    texture.float_levels.clear();
    texture.level_borders.clear();
    texture.upload(up);
    texture.samples = samples;
    texture.fixed_samples = fixed;
    let more = samples as usize - 1;
    texture.sample_texels = vec![0; n * more];
    texture.sample_floats = texture.floats.is_some().then(|| vec![[0.0; 4]; n * more]);
    texture.sample_depth = if super::objects::is_depth_format(internal) { vec![1.0; n * more] } else { Vec::new() };
    // texelFetch reads it as it is: no filtering, no mip levels.
    texture.min_filter = GL_NEAREST;
    texture.mag_filter = GL_NEAREST;
    Ok(())
}

/// The targets glBindTexture takes.
pub fn is_target(target: u32) -> bool {
    matches!(
        target,
        GL_TEXTURE_1D
            | GL_TEXTURE_2D
            | GL_TEXTURE_3D
            | GL_TEXTURE_RECTANGLE
            | GL_TEXTURE_CUBE_MAP
            | GL_TEXTURE_1D_ARRAY
            | GL_TEXTURE_2D_ARRAY
            | GL_TEXTURE_2D_MULTISAMPLE
            | GL_TEXTURE_2D_MULTISAMPLE_ARRAY
            | super::texbuffer::GL_TEXTURE_BUFFER
    )
}

/// What a texture is, by the target it was made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    D1,
    D2,
    D3,
    Cube,
    Array1,
    Array2,
    Rect,
}

impl Kind {
    pub fn of(target: u32) -> Kind {
        match binding_target(target) {
            GL_TEXTURE_1D => Kind::D1,
            GL_TEXTURE_3D => Kind::D3,
            GL_TEXTURE_CUBE_MAP => Kind::Cube,
            GL_TEXTURE_1D_ARRAY => Kind::Array1,
            GL_TEXTURE_2D_ARRAY | GL_TEXTURE_2D_MULTISAMPLE_ARRAY => Kind::Array2,
            GL_TEXTURE_RECTANGLE => Kind::Rect,
            _ => Kind::D2,
        }
    }

    /// Direct3D's view dimension of the same shape (for the level of
    /// detail `implicit_lod` finds).
    fn dimension(self) -> u32 {
        match self {
            Kind::D1 => 2,
            Kind::Array1 => 3,
            Kind::Array2 => 5,
            Kind::D3 => 8,
            Kind::Cube => 9,
            Kind::D2 | Kind::Rect => 4,
        }
    }
}

/// A sampler's parameters: a texture's own, or a sampler object's bound
/// to the unit (glBindSampler).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SamplerParams {
    pub min_filter: u32,
    pub mag_filter: u32,
    /// S, T, R.
    pub wrap: [u32; 3],
    pub border: [f32; 4],
    pub compare_mode: u32,
    pub compare_func: u32,
    /// Minimum and maximum level of detail, and the bias.
    pub lod: [f32; 3],
}

impl Default for SamplerParams {
    fn default() -> Self {
        SamplerParams {
            min_filter: GL_NEAREST_MIPMAP_LINEAR,
            mag_filter: GL_LINEAR,
            wrap: [0x2901; 3],
            border: [0.0; 4],
            compare_mode: 0,
            compare_func: 0x0203,
            lod: [-1000.0, 1000.0, 0.0],
        }
    }
}

impl SamplerParams {
    /// glTexParameter / glSamplerParameter; false for a name it is not.
    pub fn set(&mut self, pname: u32, value: [f32; 4]) -> bool {
        let v = value[0] as u32;
        match pname {
            0x2801 => self.min_filter = v,
            0x2800 => self.mag_filter = v,
            0x2802 => self.wrap[0] = v,
            0x2803 => self.wrap[1] = v,
            0x8072 => self.wrap[2] = v,
            0x1004 => self.border = value,
            0x884C => self.compare_mode = v,
            0x884D => self.compare_func = v,
            0x813A => self.lod[0] = value[0],
            0x813B => self.lod[1] = value[0],
            0x8501 => self.lod[2] = value[0],
            _ => return false,
        }
        true
    }

    pub fn get(&self, pname: u32) -> Option<Vec<f32>> {
        Some(match pname {
            0x2801 => vec![self.min_filter as f32],
            0x2800 => vec![self.mag_filter as f32],
            0x2802 => vec![self.wrap[0] as f32],
            0x2803 => vec![self.wrap[1] as f32],
            0x8072 => vec![self.wrap[2] as f32],
            0x1004 => self.border.to_vec(),
            0x884C => vec![self.compare_mode as f32],
            0x884D => vec![self.compare_func as f32],
            0x813A => vec![self.lod[0]],
            0x813B => vec![self.lod[1]],
            0x8501 => vec![self.lod[2]],
            _ => return None,
        })
    }

    pub(super) fn sampler(&self, linear: bool) -> Sampler {
        Sampler { linear, address_u: Address::from_gl(self.wrap[0]), address_v: Address::from_gl(self.wrap[1]), border: self.border }
    }

    /// Whether a sample of a texture with mip levels depends on its
    /// level of detail (a mipmap filter, or a minification filter other
    /// than the magnification one).
    pub fn needs_lod(&self, mipmapped: bool) -> bool {
        let min_linear = matches!(self.min_filter, GL_LINEAR | GL_LINEAR_MIPMAP_NEAREST | GL_LINEAR_MIPMAP_LINEAR);
        let mip = matches!(self.min_filter, GL_NEAREST_MIPMAP_NEAREST..=GL_LINEAR_MIPMAP_LINEAR);
        (mip && mipmapped) || min_linear != (self.mag_filter == GL_LINEAR)
    }

    /// The levels a sample at level of detail `lod` reads (of `levels`):
    /// the first, the second and its weight, and whether each is
    /// filtered linearly. None: the base level by the magnification
    /// filter (no level of detail known).
    pub fn levels(&self, lod: Option<f32>, levels: u32) -> (u32, u32, f32, bool) {
        let mag = self.mag_filter == GL_LINEAR;
        let Some(lod) = lod.filter(|l| !l.is_nan()) else { return (0, 0, 0.0, mag) };
        let lod = (lod + self.lod[2]).max(self.lod[0]).min(self.lod[1]);
        if lod <= 0.0 {
            return (0, 0, 0.0, mag);
        }
        let last = levels.max(1) - 1;
        let lod = lod.min(last as f32);
        match self.min_filter {
            GL_NEAREST => (0, 0, 0.0, false),
            GL_LINEAR => (0, 0, 0.0, true),
            GL_NEAREST_MIPMAP_NEAREST | GL_LINEAR_MIPMAP_NEAREST => {
                // The level nearest: ceil(lod + 0.5) - 1.
                let level = ((lod + 0.5).ceil() as u32).saturating_sub(1).min(last);
                (level, level, 0.0, self.min_filter == GL_LINEAR_MIPMAP_NEAREST)
            }
            _ => {
                let first = (lod.floor() as u32).min(last);
                let second = (first + 1).min(last);
                let weight = if second == first { 0.0 } else { lod - first as f32 };
                (first, second, weight, self.min_filter == GL_LINEAR_MIPMAP_LINEAR)
            }
        }
    }
}

/// Internal formats whose texels are floats (kept unclamped).
pub fn is_float_format(internal: u32) -> bool {
    matches!(
        internal,
        0x8814..=0x881F // RGBA32F, RGB32F, ALPHA/INTENSITY/LUMINANCE32F, RGBA16F...
            | 0x822D..=0x8230 // R16F, R32F, RG16F, RG32F
            | 0x8C3A // R11F_G11F_B10F
            | 0x8C3D // RGB9_E5
            | 0x8CAC | 0x8CAD // DEPTH_COMPONENT32F, DEPTH32F_STENCIL8
    )
}

/// Internal formats whose texels are integers (read as they are).
pub fn is_integer_format(internal: u32) -> bool {
    matches!(internal, 0x8231..=0x823C | 0x8D70..=0x8D8F | 0x906F)
}

/// The integer pixel formats (GL_RED_INTEGER...) as their plain ones.
pub fn plain_format(format: u32) -> u32 {
    match format {
        0x8D94 => 0x1903,          // RED_INTEGER: RED
        0x8D95 => 0x1904,          // GREEN_INTEGER
        0x8D96 => 0x1905,          // BLUE_INTEGER
        0x8D97 => 0x1906,          // ALPHA_INTEGER
        0x8228 => 0x8227,          // RG_INTEGER: RG
        0x8D98 => 0x1907,          // RGB_INTEGER
        0x8D99 => 0x1908,          // RGBA_INTEGER
        0x8D9A => 0x80E0,          // BGR_INTEGER
        0x8D9B => 0x80E1,          // BGRA_INTEGER
        f => f,
    }
}

/// A block-compressed internal format as Direct3D's (DXGI) format of the
/// same blocks, which `d3d11::bc` decodes; and whether alpha is forced to
/// one (DXT1 without alpha).
pub fn compressed_format(internal: u32) -> Option<(u32, bool)> {
    use crate::win32::d3d11::bc::*;
    Some(match internal {
        0x83F0 => (BC1_UNORM, true),  // COMPRESSED_RGB_S3TC_DXT1
        0x83F1 => (BC1_UNORM, false), // COMPRESSED_RGBA_S3TC_DXT1
        0x83F2 => (BC2_UNORM, false), // DXT3
        0x83F3 => (BC3_UNORM, false), // DXT5
        0x8C4C => (BC1_UNORM_SRGB, true),
        0x8C4D => (BC1_UNORM_SRGB, false),
        0x8C4E => (BC2_UNORM_SRGB, false),
        0x8C4F => (BC3_UNORM_SRGB, false),
        0x8DBB => (BC4_UNORM, false), // COMPRESSED_RED_RGTC1
        0x8DBC => (BC4_SNORM, false),
        0x8DBD => (BC5_UNORM, false), // COMPRESSED_RG_RGTC2
        0x8DBE => (BC5_SNORM, false),
        0x8E8C => (98, false), // COMPRESSED_RGBA_BPTC_UNORM: BC7
        0x8E8D => (99, false),
        _ => return None,
    })
}

/// Decode block-compressed `data` of a `width` x `height` x `depth`
/// image: its texels as floats (rows in the data's order, which is
/// OpenGL's bottom row first).
pub fn decode_compressed(internal: u32, data: &[u8], width: u32, height: u32, depth: u32) -> Option<Vec<[f32; 4]>> {
    let (format, opaque) = compressed_format(internal)?;
    let mut texels = crate::win32::d3d11::bc::decode_image(format, data, width, height, depth.max(1));
    if opaque {
        texels.iter_mut().for_each(|t| t[3] = 1.0);
    }
    // One channel (RGTC1) reads as red; two (RGTC2) as red and green.
    if matches!(internal, 0x8DBB | 0x8DBC) {
        texels.iter_mut().for_each(|t| *t = [t[0], 0.0, 0.0, 1.0]);
    } else if matches!(internal, 0x8DBD | 0x8DBE) {
        texels.iter_mut().for_each(|t| *t = [t[0], t[1], 0.0, 1.0]);
    }
    Some(texels)
}

/// A level's image as glGetTexLevelParameter reads it
/// (`Texture::level_image`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelImage {
    pub width: u32,
    pub height: u32,
    pub layers: u32,
    pub internal: u32,
    pub border: u32,
}

/// A new texture upload (glTexImage of any target, glTexSubImage,
/// glCompressedTexImage): where it goes and its texels.
#[derive(Clone, Debug, PartialEq)]
pub struct TexUpload {
    /// The target as given (a cube map face's own).
    pub target: u32,
    pub level: u32,
    pub internal: u32,
    /// Width, height, depth (layers).
    pub size: [u32; 3],
    /// A sub-image's offset (x, y, z); None for a whole image.
    pub offset: Option<[i32; 3]>,
    /// 0xAARRGGBB, bottom row first, layers after each other.
    pub texels: Vec<u32>,
    /// The same as floats, for float and integer formats.
    pub floats: Option<Vec<[f32; 4]>>,
    /// A whole image's border (`size` counts it on both sides): kept
    /// apart from the image (`borders`). A sub-image's offset counts
    /// from the border (-b).
    pub border: u32,
    /// GL_DEPTH_STENCIL data's stencil indices, one a texel (#320).
    pub stencil: Option<Vec<u8>>,
}

impl Texture {
    pub fn kind(&self) -> Kind {
        Kind::of(if self.target == 0 { GL_TEXTURE_2D } else { self.target })
    }

    /// Mip levels a sample chooses from: GL_TEXTURE_BASE_LEVEL's and
    /// those past it there are, up to GL_TEXTURE_MAX_LEVEL (at least
    /// the base one).
    pub fn level_count(&self) -> u32 {
        (1 + self.levels.len() as u32).min(self.max_level.saturating_add(1)).saturating_sub(self.base_level).max(1)
    }

    /// GL_TEXTURE_BASE_LEVEL: the level samples, texelFetch and
    /// textureSize count from.
    pub fn base(&self) -> usize {
        self.base_level as usize
    }

    /// Whether its base level is one it has (else it is incomplete,
    /// and samples read black): the base level an image, and not past
    /// GL_TEXTURE_MAX_LEVEL.
    pub fn base_present(&self) -> bool {
        let base = self.base();
        if base == 0 {
            return true;
        }
        self.base_level <= self.max_level && self.levels.get(base - 1).is_some_and(|(w, h, _)| *w > 0 && *h > 0)
    }

    /// Layers in a level (1 for a plain picture).
    pub fn layers_of(&self, level: usize) -> u32 {
        let (w, h, texels) = self.level(level);
        if w == 0 || h == 0 {
            return 1;
        }
        ((texels.len() as u32) / (w * h)).max(1)
    }

    /// Record the internal format and border glTexImage gave level
    /// `level` (after its image: a new image forgets them).
    pub fn set_level_format(&mut self, level: u32, internal: u32, border: u32) {
        let level = level as usize;
        if level >= LEVELS {
            return;
        }
        if self.level_formats.len() <= level {
            self.level_formats.resize(level + 1, None);
        }
        self.level_formats[level] = Some((internal, border));
    }

    /// A new image of level `level`: what glTexImage gave the one
    /// before is gone (its own `set_level_format` follows).
    pub fn forget_level_format(&mut self, level: u32) {
        if let Some(format) = self.level_formats.get_mut(level as usize) {
            *format = None;
        }
    }

    /// Level `level` itself as glGetTexLevelParameter reads it: width,
    /// height and layers (the given sizes, borders in), internal format
    /// and border. None: the level has no image (glTexImage never gave
    /// it one), not the nearest level there is.
    pub fn level_image(&self, level: usize) -> Option<LevelImage> {
        let (width, height, texels) = match level {
            0 => (self.width, self.height, self.texels.as_slice()),
            _ => self.levels.get(level - 1).map(|(w, h, t)| (*w, *h, t.as_slice()))?,
        };
        let given = self.level_formats.get(level).copied().flatten();
        if given.is_none() && (width == 0 || height == 0) {
            return None;
        }
        // A level made otherwise (glTexStorage, glGenerateMipmap) is of
        // the texture's format, as its base level was given.
        let base = self.level_formats.first().copied().flatten().map_or(self.internal, |(internal, _)| internal);
        let (internal, border) = given.unwrap_or((base, 0));
        let layers = if width == 0 || height == 0 { 1 } else { (texels.len() as u32 / (width * height)).max(1) };
        // A bordered level keeps its inner image (`borders`): its sizes
        // count the border on both sides (table 6.20: w_s = w_t + 2b).
        let [bx, by, bz] = self.border_widths(level).map(|b| 2 * b as u32);
        Some(LevelImage { width: width + bx, height: height + by, layers: layers + bz, internal, border })
    }

    /// A level's float texels, when its format keeps them.
    pub fn level_floats(&self, level: usize) -> Option<&[[f32; 4]]> {
        if level == 0 || self.levels.is_empty() {
            return self.floats.as_deref();
        }
        self.float_levels.get((level - 1).min(self.levels.len() - 1))?.as_deref()
    }

    /// The parameters it samples with: a sampler object's when one is
    /// bound to its unit for the draw, else its own.
    pub fn params(&self) -> SamplerParams {
        if let Some(p) = self.sampler_object {
            return p;
        }
        SamplerParams {
            min_filter: self.min_filter,
            mag_filter: self.mag_filter,
            wrap: [self.wrap_s, self.wrap_t, self.wrap_r],
            border: self.border,
            compare_mode: self.compare_mode,
            compare_func: self.compare_func,
            lod: self.lod,
        }
    }

    /// Whether sampling it depends on the level of detail.
    pub fn needs_lod(&self) -> bool {
        self.width > 0 && self.params().needs_lod(self.level_count() > 1)
    }

    /// The level of detail of a sample at `coord` whose screen-space
    /// derivatives are `ddx` and `ddy`.
    pub fn lod(&self, ddx: [f32; 4], ddy: [f32; 4], coord: [f32; 4]) -> f32 {
        let (ddx, ddy) = if self.kind() == Kind::Rect {
            let scale = |d: [f32; 4]| [d[0] / self.width.max(1) as f32, d[1] / self.height.max(1) as f32, d[2], d[3]];
            (scale(ddx), scale(ddy))
        } else {
            (ddx, ddy)
        };
        // By the base level's size.
        let (w, h, _) = self.level(self.base());
        implicit_lod(self.kind().dimension(), ddx, ddy, (w, h, self.layers_of(self.base())), coord)
    }

    /// Sample it at `coord` (as its kind reads them: s, t, r; a cube
    /// map's direction; an array's layer last) at level of detail `lod`
    /// (None: the base level, magnified), compared with `compare` (a
    /// shadow sampler), its texels moved by `offset`.
    pub fn sample(&self, coord: [f32; 4], lod: Option<f32>, compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        let p = self.params();
        let integer = is_integer_format(self.internal);
        if !self.base_present() {
            return [0.0, 0.0, 0.0, 1.0];
        }
        // Levels counted from the base one.
        let (first, second, weight, linear) = p.levels(lod, self.level_count());
        let (first, second) = (first + self.base_level, second + self.base_level);
        // Integer texels are never filtered.
        let linear = linear && !integer;
        let a = self.sample_level(&p, first as usize, linear, coord, compare, offset);
        if weight <= 0.0 || second == first || integer {
            return self.swizzled(a);
        }
        let b = self.sample_level(&p, second as usize, linear, coord, compare, offset);
        self.swizzled(core::array::from_fn(|i| a[i] + (b[i] - a[i]) * weight))
    }

    fn sample_level(&self, p: &SamplerParams, level: usize, linear: bool, coord: [f32; 4], compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        let (w, h, texels) = self.level(level);
        if w == 0 || h == 0 {
            return [0.0, 0.0, 0.0, 1.0];
        }
        if self.border_of(level) > 0 {
            return self.sample_bordered(p, level, linear, coord, compare, offset);
        }
        let layers = self.layers_of(level);
        let floats = self.level_floats(level);
        let depth = if level == 0 { self.depth.as_deref() } else { None };
        let plane = (w * h) as usize;
        let read = |layer: u32, x: i32, y: i32| -> [f32; 4] {
            let at = layer as usize * plane + (y as u32 * w + x as u32) as usize;
            if let Some(d) = depth {
                let v = d.get(at).copied().unwrap_or(1.0);
                return [v, v, v, 1.0];
            }
            match floats {
                Some(f) => f.get(at).copied().unwrap_or([0.0; 4]),
                None => raster::unpack_argb(texels.get(at).copied().unwrap_or(0)),
            }
        };
        let kind = self.kind();
        let (mut u, mut v, layer, r) = match kind {
            Kind::Cube => {
                let (face, u, v) = cube_face(coord[0], coord[1], coord[2]);
                (u, v, face.min(layers - 1), None)
            }
            Kind::D3 => (coord[0], coord[1], 0, Some(coord[2])),
            Kind::Array2 => (coord[0], coord[1], (coord[2].round().max(0.0) as u32).min(layers - 1), None),
            Kind::Array1 => (coord[0], 0.5, (coord[1].round().max(0.0) as u32).min(layers - 1), None),
            Kind::D1 => (coord[0], 0.5, 0, None),
            Kind::Rect => (coord[0] / w as f32, coord[1] / h as f32, 0, None),
            Kind::D2 => (coord[0], coord[1], 0, None),
        };
        u += offset[0] as f32 / w as f32;
        v += offset[1] as f32 / h as f32;
        let sampler = p.sampler(linear);
        let shadow = |texel: [f32; 4]| -> [f32; 4] {
            match compare {
                Some(reference) => {
                    let pass = raster::Compare::from_index(p.compare_func.wrapping_sub(0x200)).test(reference.clamp(0.0, 1.0), texel[0]);
                    [if pass { 1.0 } else { 0.0 }; 4]
                }
                None => texel,
            }
        };
        let slice = |layer: u32| -> [f32; 4] { shadow(sample_2d(&sampler, w as i32, h as i32, u, v, &|x, y| read(layer, x, y))) };
        match r {
            // A 3D texture: two slices, filtered between, or the nearest.
            Some(r) => {
                let mode = Address::from_gl(p.wrap[2]);
                let z = r * layers as f32 + offset[2] as f32;
                let at = |i: i32| raster::texture::address(i, layers as i32, mode);
                if !linear {
                    return match at(z.floor() as i32) {
                        Some(i) => slice(i as u32),
                        None => p.border,
                    };
                }
                let z = z - 0.5;
                let z0 = z.floor();
                let f = z - z0;
                let pick = |i: i32| at(i).map_or(p.border, |i| slice(i as u32));
                let (a, b) = (pick(z0 as i32), pick(z0 as i32 + 1));
                core::array::from_fn(|i| a[i] + (b[i] - a[i]) * f)
            }
            None => slice(layer),
        }
    }

    /// textureGather and textureGatherOffset: component `channel` (0 red
    /// to 3 alpha) of the 2x2 texels a bilinear sample of the base level
    /// at `coord` (moved by `offset`) reads, or each texel's depth
    /// compared with `compare`.
    pub fn gather(&self, coord: [f32; 4], channel: u32, compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        let p = self.params();
        let pick = |texel: [f32; 4]| -> f32 {
            match compare {
                Some(reference) => {
                    let pass = raster::Compare::from_index(p.compare_func.wrapping_sub(0x200)).test(reference.clamp(0.0, 1.0), texel[0]);
                    if pass { 1.0 } else { 0.0 }
                }
                None => texel[channel as usize & 3],
            }
        };
        if !self.base_present() {
            return [pick([0.0, 0.0, 0.0, 1.0]); 4];
        }
        let level = self.base();
        let (w, h, texels) = self.level(level);
        if w == 0 || h == 0 {
            return [pick([0.0, 0.0, 0.0, 1.0]); 4];
        }
        if self.border_of(level) > 0 {
            return self.gather_bordered(&p, level, coord, offset).map(pick);
        }
        let layers = self.layers_of(level);
        let (mut u, mut v, layer) = match self.kind() {
            Kind::Cube => {
                let (face, u, v) = cube_face(coord[0], coord[1], coord[2]);
                (u, v, face.min(layers - 1))
            }
            Kind::Array2 => (coord[0], coord[1], (coord[2].round().max(0.0) as u32).min(layers - 1)),
            Kind::Rect => (coord[0] / w as f32, coord[1] / h as f32, 0),
            _ => (coord[0], coord[1], 0),
        };
        u += offset[0] as f32 / w as f32;
        v += offset[1] as f32 / h as f32;
        let floats = self.level_floats(level);
        let depth = if level == 0 { self.depth.as_deref() } else { None };
        let plane = (w * h) as usize;
        let read = |x: i32, y: i32| -> [f32; 4] {
            let at = layer as usize * plane + (y as u32 * w + x as u32) as usize;
            if let Some(d) = depth {
                let v = d.get(at).copied().unwrap_or(1.0);
                return [v, v, v, 1.0];
            }
            match floats {
                Some(f) => f.get(at).copied().unwrap_or([0.0; 4]),
                None => raster::unpack_argb(texels.get(at).copied().unwrap_or(0)),
            }
        };
        gather_2d(&p.sampler(true), w as i32, h as i32, u, v, &read).map(pick)
    }

    /// texelFetch: texel (x, y) of `layer` (or a 3D texture's slice) of
    /// `level` past the base one (GL_TEXTURE_BASE_LEVEL), its raw bits
    /// (an integer texture's integers).
    pub fn fetch(&self, x: i32, y: i32, layer: i32, level: usize) -> Option<[u32; 4]> {
        if !self.base_present() || level >= self.level_count() as usize {
            return None;
        }
        let level = level + self.base();
        let (w, h, texels) = self.level(level);
        let layers = self.layers_of(level) as i32;
        let (y, layer) = if matches!(self.kind(), Kind::D1 | Kind::Array1) { (0, if self.kind() == Kind::Array1 { y } else { 0 }) } else { (y, layer) };
        if x < 0 || y < 0 || layer < 0 || x as u32 >= w || y as u32 >= h || layer >= layers {
            return None;
        }
        let at = layer as usize * (w * h) as usize + (y as u32 * w + x as u32) as usize;
        if let (Some(depth), 0) = (&self.depth, level) {
            let d = depth.get(at).copied().unwrap_or(1.0).to_bits();
            return Some([d, d, d, 1.0f32.to_bits()]);
        }
        Some(match self.level_floats(level) {
            Some(f) => f.get(at).copied().unwrap_or([0.0; 4]).map(f32::to_bits),
            None => raster::unpack_argb(texels.get(at).copied().unwrap_or(0)).map(f32::to_bits),
        })
    }

    /// texelFetch of a multisample texture: sample `sample` of the texel
    /// (x, y) of layer `layer`; None outside it or past its samples.
    pub fn fetch_sample(&self, x: i32, y: i32, layer: i32, sample: i32) -> Option<[u32; 4]> {
        if sample < 0 || sample as u32 >= self.samples.max(1) {
            return None;
        }
        // A 2D one has no layers (whatever the third coordinate holds).
        let layer = if self.target == GL_TEXTURE_2D_MULTISAMPLE_ARRAY { layer } else { 0 };
        if sample == 0 {
            return self.fetch(x, y, layer, 0);
        }
        let (w, h) = (self.width, self.height);
        if x < 0 || y < 0 || layer < 0 || x as u32 >= w || y as u32 >= h || layer as u32 >= self.layers.max(1) {
            return None;
        }
        let at = (sample as usize - 1) * self.texels.len() + layer as usize * (w * h) as usize + (y as u32 * w + x as u32) as usize;
        if self.depth.is_some() && !self.sample_depth.is_empty() {
            let d = self.sample_depth.get(at)?.to_bits();
            return Some([d, d, d, 1.0f32.to_bits()]);
        }
        if let Some(floats) = &self.sample_floats {
            return Some(floats.get(at)?.map(f32::to_bits));
        }
        Some(raster::unpack_argb(*self.sample_texels.get(at)?).map(f32::to_bits))
    }

    /// textureSize: width, height (an array's layers for 1D arrays) and
    /// depth or layers of `level` past the base one, and the number of
    /// levels from the base.
    pub fn size_of(&self, level: usize) -> [f32; 4] {
        let level = level + self.base();
        let (w, h, _) = self.level(level);
        let layers = self.layers_of(level) as f32;
        let levels = self.level_count() as f32;
        match self.kind() {
            Kind::D1 => [w as f32, 0.0, 0.0, levels],
            Kind::Array1 => [w as f32, layers, 0.0, levels],
            Kind::D3 | Kind::Array2 => [w as f32, h as f32, layers, levels],
            _ => [w as f32, h as f32, 0.0, levels],
        }
    }

    /// Store an upload (its target already found to be this texture's).
    /// False when a sub-image does not fit.
    pub fn upload(&mut self, up: TexUpload) -> bool {
        let face = up.target.wrapping_sub(GL_TEXTURE_CUBE_MAP_POSITIVE_X);
        let face = (face < 6).then_some(face);
        let level = up.level as usize;
        // (A level number a call did not check: the levels were made up to
        // it, 4 Gi of them, #351.)
        if level >= LEVELS {
            return false;
        }
        if let Some(offset) = up.offset {
            if let Some(stencil) = &up.stencil {
                self.sub_stencil(level, face, offset, up.size, stencil);
            }
            return self.sub_image(level, face, offset, up.size, &up.texels, up.floats.as_deref());
        }
        // A bordered image: its border apart, the inner image stored as
        // any (a border-less one forgets the level's border).
        if up.border == 0 {
            self.forget_border(level);
        }
        let Some(mut up) = self.split_border(up) else { return false };
        let [w, h, d] = up.size;
        // Its stencil, when it is depth and stencil data of the size it
        // is (a cube map's face: its sixth of the level).
        let stencil = up.stencil.take().filter(|s| s.len() == (w * h * d.max(1)) as usize);
        match (face, stencil) {
            (Some(face), Some(s)) => {
                let plane = (w * h) as usize;
                let mut all = self.stencil_of(level).filter(|all| all.len() == plane * 6).map(<[u8]>::to_vec).unwrap_or_else(|| vec![0; plane * 6]);
                all[face as usize * plane..(face as usize + 1) * plane].copy_from_slice(&s);
                self.set_stencil(level, Some(all));
            }
            (_, stencil) => self.set_stencil(level, stencil),
        }
        let keeps_floats = up.floats.is_some() || is_float_format(up.internal) || is_integer_format(up.internal);
        // Its format, without a border (glTexImage's own record follows).
        self.set_level_format(up.level, up.internal, 0);
        if level == 0 {
            self.internal = up.internal;
            self.depth = None;
        }
        let floats = keeps_floats.then(|| up.floats.clone().unwrap_or_else(|| up.texels.iter().map(|&t| raster::unpack_argb(t)).collect()));
        match face {
            // A cube map's face: one layer of six.
            Some(face) => {
                let plane = (w * h) as usize;
                let (old_w, old_h, _) = self.level(level);
                let same = level != 0 || (old_w, old_h) == (w, h);
                let (texels, float_slot) = self.level_storage(level, w, h);
                if !same || texels.len() != plane * 6 {
                    *texels = vec![0; plane * 6];
                }
                let start = face as usize * plane;
                let n = up.texels.len().min(plane);
                texels[start..start + n].copy_from_slice(&up.texels[..n]);
                if let Some(f) = floats {
                    let slot = float_slot.get_or_insert_with(|| vec![[0.0; 4]; plane * 6]);
                    if slot.len() != plane * 6 {
                        *slot = vec![[0.0; 4]; plane * 6];
                    }
                    let n = f.len().min(plane);
                    slot[start..start + n].copy_from_slice(&f[..n]);
                }
                if level == 0 {
                    self.width = w;
                    self.height = h;
                    self.layers = 6;
                }
            }
            None => {
                let (texels, float_slot) = self.level_storage(level, w, h);
                *texels = up.texels;
                *float_slot = floats;
                if level == 0 {
                    self.width = w;
                    self.height = h;
                    self.layers = d.max(1);
                }
            }
        }
        true
    }

    /// A level's texels and float texels, made `w` x `h` (the level
    /// itself for level 0).
    fn level_storage(&mut self, level: usize, w: u32, h: u32) -> (&mut Vec<u32>, &mut Option<Vec<[f32; 4]>>) {
        if level == 0 {
            self.width = w;
            self.height = h;
            return (&mut self.texels, &mut self.floats);
        }
        let index = level - 1;
        if self.levels.len() <= index {
            self.levels.resize(index + 1, (0, 0, Vec::new()));
        }
        if self.float_levels.len() < self.levels.len() {
            self.float_levels.resize(self.levels.len(), None);
        }
        let entry = &mut self.levels[index];
        entry.0 = w;
        entry.1 = h;
        (&mut entry.2, &mut self.float_levels[index])
    }

    /// Level `level`'s stencil indices (`stencil_levels`).
    pub fn stencil_of(&self, level: usize) -> Option<&[u8]> {
        self.stencil_levels.get(level)?.as_deref()
    }

    /// Give level `level` its stencil indices, or forget them.
    pub fn set_stencil(&mut self, level: usize, stencil: Option<Vec<u8>>) {
        if self.stencil_levels.len() <= level {
            if stencil.is_none() {
                return;
            }
            self.stencil_levels.resize(level + 1, None);
        }
        self.stencil_levels[level] = stencil;
    }

    /// A sub-image's stencil indices into the level's (made zero first
    /// when it has none), the texels inside the level only.
    fn sub_stencil(&mut self, level: usize, face: Option<u32>, offset: [i32; 3], size: [u32; 3], stencil: &[u8]) {
        let (tw, th, _) = self.level(level);
        let layers = self.layers_of(level) as i32;
        let plane = (tw * th) as usize;
        let mut all = self.stencil_of(level).filter(|s| s.len() == plane * layers as usize).map(<[u8]>::to_vec).unwrap_or_else(|| vec![0; plane * layers as usize]);
        let [x, y, z] = offset;
        let z = face.map_or(z, |f| f as i32);
        let [w, h, d] = size;
        let d = if face.is_some() { 1 } else { d.max(1) };
        for (i, (column, row, layer)) in super::packing::positions([w, h, d]).enumerate() {
            let (tx, ty, tz) = (x + column as i32, y + row as i32, z + layer as i32);
            if tx < 0 || ty < 0 || tz < 0 || tx as u32 >= tw || ty as u32 >= th || tz >= layers {
                continue;
            }
            if let Some(slot) = all.get_mut(tz as usize * plane + (ty as u32 * tw + tx as u32) as usize) {
                *slot = stencil.get(i).copied().unwrap_or(0);
            }
        }
        self.set_stencil(level, Some(all));
    }

    #[allow(clippy::too_many_arguments)]
    fn sub_image(&mut self, level: usize, face: Option<u32>, offset: [i32; 3], size: [u32; 3], texels: &[u32], floats: Option<&[[f32; 4]]>) -> bool {
        let (tw, th, _) = self.level(level);
        let layers = self.layers_of(level) as i32;
        let [x, y, z] = offset;
        // Offsets count from the border: -b is its first texel.
        let [bx, by, bz] = self.border_widths(level);
        let bz = if face.is_some() { 0 } else { bz };
        let z = face.map_or(z, |f| f as i32);
        let [w, h, d] = size;
        let d = if face.is_some() { 1 } else { d.max(1) };
        if x < -bx || y < -by || z < -bz || x + w as i32 > tw as i32 + bx || y + h as i32 > th as i32 + by || z + d as i32 > layers + bz {
            return false;
        }
        let floats_kept = self.level_floats(level).is_some();
        let plane = (tw * th) as usize;
        for layer in 0..d {
            for row in 0..h {
                for column in 0..w {
                    let from = ((layer * h + row) * w + column) as usize;
                    let texel = texels.get(from).copied().unwrap_or(0);
                    let float = floats.and_then(|f| f.get(from).copied()).unwrap_or_else(|| raster::unpack_argb(texel));
                    let (tx, ty, tz) = (x + column as i32, y + row as i32, z + layer as i32);
                    if tx < 0 || ty < 0 || tz < 0 || tx as u32 >= tw || ty as u32 >= th || tz >= layers {
                        // A border texel: a cube map's face is its layer.
                        let (face_of, slice) = match face {
                            Some(f) => (f, 0),
                            None => (0, tz),
                        };
                        let value = if floats_kept { float } else { raster::unpack_argb(texel) };
                        self.write_border_texel(level, face_of, tx, ty, slice, value);
                        continue;
                    }
                    let to = tz as usize * plane + (ty as u32 * tw + tx as u32) as usize;
                    let (stored, stored_floats) = self.level_slots(level);
                    if let Some(t) = stored.get_mut(to) {
                        *t = texel;
                    }
                    if floats_kept {
                        if let Some(f) = stored_floats.and_then(|f| f.get_mut(to)) {
                            *f = float;
                        }
                    }
                }
            }
        }
        true
    }

    fn level_slots(&mut self, level: usize) -> (&mut Vec<u32>, Option<&mut Vec<[f32; 4]>>) {
        if level == 0 || self.levels.is_empty() {
            return (&mut self.texels, self.floats.as_mut());
        }
        let index = (level - 1).min(self.levels.len() - 1);
        (&mut self.levels[index].2, self.float_levels.get_mut(index).and_then(Option::as_mut))
    }

    /// glGenerateMipmap: each level half the one before, down to one
    /// texel (a 2x2 box; a 3D texture's slices halve too; an array's
    /// layers and a cube map's faces each on their own).
    /// From GL_TEXTURE_BASE_LEVEL: the levels up to it stay.
    pub fn generate_mipmaps(&mut self) {
        let base = self.base().min(self.levels.len());
        let three_d = self.kind() == Kind::D3;
        let mut layers = self.layers_of(base);
        let (mut w, mut h, texels) = self.level(base);
        let mut current: Vec<[f32; 4]> = match self.level_floats(base) {
            Some(f) => f.to_vec(),
            None => texels.iter().map(|&t| raster::unpack_argb(t)).collect(),
        };
        let floats = self.floats.is_some();
        self.levels.truncate(base);
        self.float_levels.truncate(base);
        self.level_borders.truncate(base + 1);
        if w == 0 || h == 0 {
            return;
        }
        while w > 1 || h > 1 || (three_d && layers > 1) {
            let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
            let nl = if three_d { (layers / 2).max(1) } else { layers };
            let mut next = Vec::with_capacity((nw * nh * nl) as usize);
            for l in 0..nl {
                for y in 0..nh {
                    for x in 0..nw {
                        let mut sum = [0.0f32; 4];
                        let deep = if three_d && layers > 1 { 2 } else { 1 };
                        let n = (4 * deep) as f32;
                        for dl in 0..deep {
                            let sl = if three_d { (2 * l + dl).min(layers - 1) } else { l };
                            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                                let (sx, sy) = ((2 * x + dx).min(w - 1), (2 * y + dy).min(h - 1));
                                let c = current[((sl * h + sy) * w + sx) as usize];
                                for i in 0..4 {
                                    sum[i] += c[i] / n;
                                }
                            }
                        }
                        next.push(sum);
                    }
                }
            }
            self.levels.push((nw, nh, next.iter().map(|c| raster::pack_argb(*c)).collect()));
            self.float_levels.push(floats.then(|| next.clone()));
            (w, h, layers, current) = (nw, nh, nl, next);
        }
        // A bordered base level: each level made has its border.
        self.derive_borders(base);
    }

    /// One layer (a cube map's face) of a level: its size and texels.
    pub fn slice(&self, level: usize, layer: u32) -> (u32, u32, &[u32]) {
        let (w, h, texels) = self.level(level);
        let plane = (w * h) as usize;
        let start = (layer as usize * plane).min(texels.len());
        let end = (start + plane).min(texels.len());
        (w, h, &texels[start..end])
    }

    /// Write one layer of a level (what a framebuffer object drew into
    /// it), and its floats when the level keeps them.
    pub fn write_slice(&mut self, level: usize, layer: u32, texels: Vec<u32>, floats: Option<Vec<[f32; 4]>>) {
        let (w, h, _) = self.level(level);
        let plane = (w * h) as usize;
        if texels.len() != plane {
            return;
        }
        let start = layer as usize * plane;
        let (stored, stored_floats) = self.level_slots(level);
        if stored.len() >= start + plane {
            stored[start..start + plane].copy_from_slice(&texels);
        }
        if let Some(sf) = stored_floats {
            let values = floats.unwrap_or_else(|| texels.iter().map(|&t| raster::unpack_argb(t)).collect());
            if sf.len() >= start + plane {
                sf[start..start + plane].copy_from_slice(&values);
            }
        }
    }

    /// One layer of a level as floats (its float texels, else its bytes).
    pub fn slice_floats(&self, level: usize, layer: u32) -> Option<Vec<[f32; 4]>> {
        let f = self.level_floats(level)?;
        let (w, h, _) = self.level(level);
        let plane = (w * h) as usize;
        f.get(layer as usize * plane..(layer as usize + 1) * plane).map(<[[f32; 4]]>::to_vec)
    }
}

/// Texels of `format` and `kind` in `bytes` (a `size` block, each group
/// where `layout` puts it: the unpack modes, `packing::layout`) as
/// floats, unclamped: what a float or integer internal format keeps
/// (integers as their bits when `integer`).
pub fn decode_floats(bytes: &[u8], layout: &super::packing::Layout, size: [u32; 3], format: u32, kind: u32, integer: bool) -> Vec<[f32; 4]> {
    let format = plain_format(format);
    let components = match format {
        0x1907 | 0x80E0 => 3,
        0x1908 | 0x80E1 => 4,
        0x190A | 0x8227 => 2,
        _ => 1,
    };
    let element = match kind {
        0x1400 | 0x1401 => 1,
        0x1402 | 0x1403 | 0x140B => 2,
        _ => 4,
    };
    // A packed type: the whole texel in one element, its fields as
    // `packing` lays them out.
    let packed = super::packing::packed(kind);
    let [width, rows, depth] = size;
    let mut out = Vec::with_capacity((width * rows * depth) as usize);
    for (column, row, z) in super::packing::positions(size) {
        let base = layout.offset(column, row, z) as usize;
        let fields = packed.map(|p| {
            let b = |k: usize| if k < p.bytes as usize { bytes.get(base + k).copied().unwrap_or(0) } else { 0 };
            p.unpack(u32::from_le_bytes([b(0), b(1), b(2), b(3)]))
        });
        let c = |i: usize| -> f32 {
            if let Some(fields) = fields {
                return fields[i.min(3)];
            }
            if i >= components as usize {
                return 0.0;
            }
            let at = base + i * element as usize;
            let b = |k: usize| bytes.get(at + k).copied().unwrap_or(0);
            let (value, int): (f32, i64) = match kind {
                0x1400 => (b(0) as i8 as f32 / 127.0, b(0) as i8 as i64),
                0x1401 => (b(0) as f32 / 255.0, b(0) as i64),
                0x1402 => {
                    let v = i16::from_le_bytes([b(0), b(1)]);
                    (v as f32 / 32767.0, v as i64)
                }
                0x1403 => {
                    let v = u16::from_le_bytes([b(0), b(1)]);
                    (v as f32 / 65535.0, v as i64)
                }
                0x1404 => {
                    let v = i32::from_le_bytes([b(0), b(1), b(2), b(3)]);
                    ((f64::from(v) / 2_147_483_647.0) as f32, v as i64)
                }
                0x1405 => {
                    let v = u32::from_le_bytes([b(0), b(1), b(2), b(3)]);
                    ((f64::from(v) / 4_294_967_295.0) as f32, v as i64)
                }
                0x140B => {
                    let v = super::objects::half(u16::from_le_bytes([b(0), b(1)]));
                    (v, v as i64)
                }
                _ => {
                    let v = f32::from_le_bytes([b(0), b(1), b(2), b(3)]);
                    (v, v as i64)
                }
            };
            if integer {
                f32::from_bits(int as u32)
            } else {
                value
            }
        };
        let (one, zero) = if integer { (f32::from_bits(1), 0.0) } else { (1.0, 0.0) };
        out.push(match format {
            0x1907 => [c(0), c(1), c(2), one],
            0x80E0 => [c(2), c(1), c(0), one],
            0x1908 => [c(0), c(1), c(2), c(3)],
            0x80E1 => [c(2), c(1), c(0), c(3)],
            0x190A => [c(0), c(0), c(0), c(1)],
            0x8227 => [c(0), c(1), zero, one],
            0x1906 => [zero, zero, zero, c(0)],
            0x1903 | 0x1902 => [c(0), zero, zero, one],
            0x1904 => [zero, c(0), zero, one],
            0x1905 => [zero, zero, c(0), one],
            _ => [c(0), c(0), c(0), one],
        });
    }
    out
}
