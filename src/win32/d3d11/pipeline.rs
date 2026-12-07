//! Direct3D 11's pipeline on the software rasterizer: resources and views
//! in host memory, the input assembler, the vertex and pixel shaders run
//! by the DXBC interpreter (`dxbc`), rasterization (`win32::raster`) and
//! the output merger (depth and stencil tests, blending, writes in the
//! target's format). Nothing here touches the program's memory: the COM
//! layer (`api`) reads its structures into these.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{collections::HashMap, rc::Rc};

use super::bc;
use super::dxbc::{self, Bindings, Invocation, Lod, Shader};
use super::format;
use crate::win32::raster::{
    self,
    texture::{sample_2d, Address, Sampler as RasterSampler},
    Compare, Convention, Cull, Setup, Vertex, Viewport,
};

/// A texture's description and contents: each subresource (mip level,
/// then array slice: `mip + slice * mips`) tightly packed, rows of
/// elements, then depth slices. An element is a texel, or for a
/// block-compressed format a 4x4 block (rows of blocks, a level's size
/// rounded up to whole blocks).
#[derive(Clone, Debug, Default)]
pub struct Texture {
    pub format: u32,
    pub width: u32,
    pub height: u32,
    /// Depth of a 3D texture (1 otherwise).
    pub depth: u32,
    /// Array slices (6 per cube).
    pub array: u32,
    pub mips: u32,
    pub data: Vec<Vec<u8>>,
}

impl Texture {
    pub fn new(format: u32, width: u32, height: u32, depth: u32, array: u32, mips: u32) -> Self {
        let (width, height, depth, array) = (width.max(1), height.max(1), depth.max(1), array.max(1));
        let full = 32 - width.max(height).max(depth).leading_zeros();
        let mips = if mips == 0 { full } else { mips.min(full) };
        let mut texture = Texture { format, width, height, depth, array, mips, data: Vec::new() };
        let size = texture.element_size();
        for _slice in 0..array {
            for mip in 0..mips {
                let (w, h, d) = texture.mip_elements(mip);
                texture.data.push(vec![0; w as usize * h as usize * d as usize * size]);
            }
        }
        texture
    }

    /// Texels per element side: 4 for a block-compressed format, else 1.
    pub fn block(&self) -> u32 {
        if bc::is_compressed(self.format) { 4 } else { 1 }
    }

    pub fn is_compressed(&self) -> bool {
        bc::is_compressed(self.format)
    }

    /// A level's size in elements (texels, or blocks).
    pub fn mip_elements(&self, mip: u32) -> (u32, u32, u32) {
        let (w, h, d) = self.mip_size(mip);
        let b = self.block();
        (w.div_ceil(b), h.div_ceil(b), d)
    }

    pub fn mip_size(&self, mip: u32) -> (u32, u32, u32) {
        ((self.width >> mip).max(1), (self.height >> mip).max(1), (self.depth >> mip).max(1))
    }

    /// Bytes per element (a texel, or a block).
    pub fn element_size(&self) -> usize {
        bc::block_bytes(self.format).unwrap_or_else(|| format::size(self.format).unwrap_or(4) as usize)
    }

    /// Bytes per row of elements (of blocks: four rows of texels).
    pub fn row_pitch(&self, mip: u32) -> usize {
        self.mip_elements(mip).0 as usize * self.element_size()
    }

    pub fn subresource(&self, mip: u32, slice: u32) -> usize {
        (mip + slice * self.mips) as usize
    }

    /// Mip level and slice of a subresource index.
    pub fn split(&self, subresource: u32) -> (u32, u32) {
        (subresource % self.mips.max(1), subresource / self.mips.max(1))
    }

    /// Byte offset of element (x, y, z) in a subresource of level `mip`.
    pub fn offset(&self, mip: u32, x: u32, y: u32, z: u32) -> usize {
        let (w, h, _) = self.mip_elements(mip);
        ((z as usize * h as usize + y as usize) * w as usize + x as usize) * self.element_size()
    }
}

#[derive(Clone, Debug)]
pub enum Data {
    Buffer(Vec<u8>),
    Texture(Texture),
}

/// A buffer or texture.
#[derive(Clone, Debug)]
pub struct Resource {
    pub data: Data,
    /// D3D11_RESOURCE_DIMENSION: 1 buffer, 2 1D, 3 2D, 4 3D.
    pub dimension: u32,
    pub usage: u32,
    pub bind: u32,
    pub cpu_access: u32,
    pub misc: u32,
    pub stride: u32,
    pub samples: u32,
}

impl Resource {
    pub fn texture(&self) -> Option<&Texture> {
        match &self.data {
            Data::Texture(t) => Some(t),
            Data::Buffer(_) => None,
        }
    }

    pub fn texture_mut(&mut self) -> Option<&mut Texture> {
        match &mut self.data {
            Data::Texture(t) => Some(t),
            Data::Buffer(_) => None,
        }
    }

    pub fn buffer(&self) -> Option<&Vec<u8>> {
        match &self.data {
            Data::Buffer(b) => Some(b),
            Data::Texture(_) => None,
        }
    }
}

/// A view of (part of) a resource: render target, depth-stencil or
/// shader resource view.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct View {
    pub resource: u32,
    /// 0: the resource's own.
    pub format: u32,
    /// The view's D3D11_*_DIMENSION.
    pub dimension: u32,
    pub first_mip: u32,
    pub mips: u32,
    pub first_slice: u32,
    pub slices: u32,
    /// Buffer views: first element and count.
    pub first_element: u32,
    pub elements: u32,
    /// DSV flags (read-only depth/stencil).
    pub flags: u32,
}

impl View {
    pub fn format_of(&self, texture: &Texture) -> u32 {
        if self.format == 0 || !format::is_known(self.format) { texture.format } else { self.format }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sampler {
    pub filter: u32,
    pub address: [u32; 3],
    pub mip_bias: f32,
    pub compare: u32,
    pub border: [f32; 4],
    pub min_lod: f32,
    pub max_lod: f32,
}

impl Default for Sampler {
    fn default() -> Self {
        // D3D11's default: linear, clamp.
        Self { filter: 0x15, address: [3, 3, 3], mip_bias: 0.0, compare: 8, border: [1.0; 4], min_lod: f32::MIN, max_lod: f32::MAX }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct InputElement {
    pub name: String,
    pub index: u32,
    pub format: u32,
    pub slot: u32,
    pub offset: u32,
    pub per_instance: bool,
    pub step_rate: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterizerState {
    pub wireframe: bool,
    /// D3D11_CULL_MODE: 1 none, 2 front, 3 back.
    pub cull: u32,
    pub front_ccw: bool,
    pub scissor: bool,
    pub depth_clip: bool,
}

impl Default for RasterizerState {
    fn default() -> Self {
        Self { wireframe: false, cull: 3, front_ccw: false, scissor: false, depth_clip: true }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StencilOps {
    pub fail: u32,
    pub depth_fail: u32,
    pub pass: u32,
    pub func: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DepthStencilState {
    pub depth: bool,
    pub depth_write: bool,
    pub depth_func: u32,
    pub stencil: bool,
    pub read_mask: u8,
    pub write_mask: u8,
    pub front: StencilOps,
    pub back: StencilOps,
}

impl Default for DepthStencilState {
    fn default() -> Self {
        let keep = StencilOps { fail: 1, depth_fail: 1, pass: 1, func: 8 };
        Self { depth: true, depth_write: true, depth_func: 2, stencil: false, read_mask: 0xFF, write_mask: 0xFF, front: keep, back: keep }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlendState {
    pub independent: bool,
    pub targets: [raster::Blend; 8],
}

impl Default for BlendState {
    fn default() -> Self {
        Self { independent: false, targets: [raster::Blend::default(); 8] }
    }
}

/// D3D11_BLEND as the rasterizer's factor.
pub fn blend_factor(value: u32) -> raster::Factor {
    use raster::Factor::*;
    match value {
        1 => Zero,
        3 | 16 => SrcColor,
        4 | 17 => InvSrcColor,
        5 | 18 => SrcAlpha,
        6 | 19 => InvSrcAlpha,
        7 => DstAlpha,
        8 => InvDstAlpha,
        9 => DstColor,
        10 => InvDstColor,
        11 => SrcAlphaSaturate,
        14 => Constant,
        15 => InvConstant,
        _ => One,
    }
}

pub fn blend_op(value: u32) -> raster::BlendOp {
    use raster::BlendOp::*;
    match value {
        2 => Subtract,
        3 => ReverseSubtract,
        4 => Min,
        5 => Max,
        _ => Add,
    }
}

/// D3D11_COMPARISON_FUNC (1 never .. 8 always).
pub fn comparison(value: u32) -> Compare {
    Compare::from_index(value.saturating_sub(1))
}

/// A bound constant buffer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ConstantBuffer {
    pub resource: u32,
    /// In 16-byte constants (VSSetConstantBuffers1).
    pub first: u32,
}

/// What a shader stage has bound.
#[derive(Clone, Debug, Default)]
pub struct Stage {
    pub shader: Option<Rc<Shader>>,
    pub constants: [Option<ConstantBuffer>; 14],
    pub resources: Vec<Option<View>>,
    pub samplers: [Option<Sampler>; 16],
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VertexBuffer {
    pub resource: u32,
    pub stride: u32,
    pub offset: u32,
}

/// The state a draw uses.
#[derive(Clone, Debug, Default)]
pub struct Pipeline {
    pub topology: u32,
    pub layout: Option<Rc<Vec<InputElement>>>,
    pub vertex_buffers: [Option<VertexBuffer>; 16],
    /// Buffer, format (R16_UINT or R32_UINT), offset.
    pub index_buffer: Option<(u32, u32, u32)>,
    pub vs: Stage,
    /// The geometry stage, between the vertex stage and the rasterizer
    /// when it has a shader.
    pub gs: Stage,
    pub ps: Stage,
    pub render_targets: [Option<View>; 8],
    pub depth_stencil: Option<View>,
    pub viewports: Vec<[f32; 6]>,
    pub scissors: Vec<[i32; 4]>,
    pub rasterizer: RasterizerState,
    pub depth_state: DepthStencilState,
    pub stencil_ref: u32,
    pub blend: BlendState,
    pub blend_factor: [f32; 4],
}

/// A draw call's vertices.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DrawCall {
    /// count, first vertex, instances, first instance
    Vertices(u32, u32, u32, u32),
    /// count, first index, base vertex, instances, first instance
    Indexed(u32, u32, i32, u32, u32),
}

/// The shaders' view of resources, constants and samplers.
struct Binds<'a> {
    resources: &'a HashMap<u32, Resource>,
    stage: &'a Stage,
    /// Block-compressed subresources decoded so far in this draw:
    /// (resource, subresource) to RGBA texels.
    decoded: core::cell::RefCell<HashMap<(u32, usize), Rc<Vec<[f32; 4]>>>>,
}

/// The texture coordinate of a cube map direction: face and (u, v).
fn cube_face(x: f32, y: f32, z: f32) -> (u32, f32, f32) {
    let (ax, ay, az) = (x.abs(), y.abs(), z.abs());
    let (face, sc, tc, ma) = if ax >= ay && ax >= az {
        if x >= 0.0 { (0, -z, -y, ax) } else { (1, z, -y, ax) }
    } else if ay >= az {
        if y >= 0.0 { (2, x, z, ay) } else { (3, x, -z, ay) }
    } else if z >= 0.0 {
        (4, x, -y, az)
    } else {
        (5, -x, -y, az)
    };
    let ma = if ma == 0.0 { 1.0 } else { ma };
    (face, (sc / ma + 1.0) * 0.5, (tc / ma + 1.0) * 0.5)
}

/// The level of detail from a coordinate's screen-space derivatives,
/// for a view of `dimension` (its SRV D3D11_SRV_DIMENSION) whose first
/// level is `size` texels: log2 of the longer of the two footprints, in
/// texels (-inf without derivatives).
pub fn implicit_lod(dimension: u32, ddx: [f32; 4], ddy: [f32; 4], size: (u32, u32, u32), coord: [f32; 4]) -> f32 {
    let (w, h, d) = (size.0 as f32, size.1 as f32, size.2 as f32);
    let length = |v: [f32; 4]| -> f32 {
        match dimension {
            // 1D (array): u only.
            2 | 3 => (v[0] * w).abs(),
            // 3D: u, v and w.
            8 => ((v[0] * w).powi(2) + (v[1] * h).powi(2) + (v[2] * d).powi(2)).sqrt(),
            // Cube: the direction's change over the face (its coordinates
            // are direction / major axis, halved).
            9 | 10 => {
                let major = coord[0].abs().max(coord[1].abs()).max(coord[2].abs()).max(f32::MIN_POSITIVE);
                (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() * w / (2.0 * major)
            }
            _ => ((v[0] * w).powi(2) + (v[1] * h).powi(2)).sqrt(),
        }
    };
    let rho = length(ddx).max(length(ddy));
    if rho.is_nan() { 0.0 } else { rho.log2() }
}

/// Which levels a sample reads: the first and second level (relative to
/// the view's first), the weight of the second, and whether texels are
/// filtered linearly (the magnification filter when `lod` <= 0, the
/// minification one otherwise). `lod` is clamped to the sampler's range
/// and the view's `mips` levels; a point mip filter takes the nearest.
pub fn mip_levels(sampler: &Sampler, lod: f32, mips: u32) -> (u32, u32, f32, bool) {
    let lod = if lod.is_nan() { 0.0 } else { lod };
    let lod = lod.max(sampler.min_lod).min(sampler.max_lod);
    let anisotropic = sampler.filter & 0x40 != 0;
    let magnify = lod <= 0.0;
    let linear = anisotropic || if magnify { sampler.filter & 0x4 != 0 } else { sampler.filter & 0x10 != 0 };
    let last = mips.max(1) - 1;
    let lod = lod.clamp(0.0, last as f32);
    if anisotropic || sampler.filter & 0x1 != 0 {
        let first = (lod.floor() as u32).min(last);
        let second = if lod > first as f32 { (first + 1).min(last) } else { first };
        let weight = if second == first { 0.0 } else { lod - first as f32 };
        (first, second, weight, linear)
    } else {
        let level = ((lod + 0.5).floor() as u32).min(last);
        (level, level, 0.0, linear)
    }
}

impl<'a> Binds<'a> {
    fn new(resources: &'a HashMap<u32, Resource>, stage: &'a Stage) -> Self {
        Binds { resources, stage, decoded: core::cell::RefCell::new(HashMap::new()) }
    }

    fn view(&self, slot: u32) -> Option<(&View, &Resource)> {
        let view = self.stage.resources.get(slot as usize)?.as_ref()?;
        Some((view, self.resources.get(&view.resource)?))
    }

    /// A block-compressed subresource as RGBA texels (decoded once per draw).
    fn decoded(&self, resource: u32, t: &Texture, mip: u32, subresource: usize) -> Rc<Vec<[f32; 4]>> {
        if let Some(texels) = self.decoded.borrow().get(&(resource, subresource)) {
            return texels.clone();
        }
        let (w, h, d) = t.mip_size(mip);
        let texels = Rc::new(bc::decode_image(t.format, t.data.get(subresource).map_or(&[][..], Vec::as_slice), w, h, d));
        self.decoded.borrow_mut().insert((resource, subresource), texels.clone());
        texels
    }

    /// Sample one level `mip` (absolute) of a texture view.
    #[allow(clippy::too_many_arguments)]
    fn sample_level(&self, view: &View, t: &Texture, s: &Sampler, mip: u32, linear: bool, coord: [f32; 4], compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        let format = view.format_of(t);
        let mip = mip.min(t.mips - 1);
        let (w, h, d) = t.mip_size(mip);
        // TEXTURE1D(ARRAY) 2/3, TEXTURE2D(ARRAY) 4/5, 3D 8, CUBE 9/10.
        let (u, v, slice, z) = match view.dimension {
            2 => (coord[0], 0.5, view.first_slice, 0),
            3 => (coord[0], 0.5, view.first_slice + coord[1].round().max(0.0) as u32, 0),
            5 => (coord[0], coord[1], view.first_slice + coord[2].round().max(0.0) as u32, 0),
            8 => (coord[0], coord[1], 0, ((coord[2] * d as f32).floor().max(0.0) as u32).min(d - 1)),
            9 | 10 => {
                let (face, u, v) = cube_face(coord[0], coord[1], coord[2]);
                let cube = if view.dimension == 10 { coord[3].round().max(0.0) as u32 } else { 0 };
                (u, v, view.first_slice + cube * 6 + face, 0)
            }
            _ => (coord[0], coord[1], view.first_slice, 0),
        };
        let slice = slice.min(t.array - 1);
        let subresource = t.subresource(mip, slice);
        let Some(data) = t.data.get(subresource) else { return [0.0; 4] };
        let (u, v) = (u + offset[0] as f32 / w as f32, v + offset[1] as f32 / h as f32);
        let decoded = t.is_compressed().then(|| self.decoded(view.resource, t, mip, subresource));
        let size = t.element_size();
        let row = w as usize * size;
        let plane = row * h as usize;
        let fetch = |x: i32, y: i32| -> [f32; 4] {
            let texel = match &decoded {
                Some(texels) => texels.get((z as usize * h as usize + y as usize) * w as usize + x as usize).copied().unwrap_or([0.0; 4]),
                None => {
                    let at = z as usize * plane + y as usize * row + x as usize * size;
                    data.get(at..at + size).map(|b| format::read_f32(format, b)).unwrap_or([0.0; 4])
                }
            };
            match compare {
                Some(reference) => {
                    let passed = comparison(s.compare).test(reference.clamp(0.0, 1.0), texel[0]);
                    let v = if passed { 1.0 } else { 0.0 };
                    [v, v, v, v]
                }
                None => texel,
            }
        };
        let sampler = RasterSampler {
            linear,
            address_u: Address::from_d3d(s.address[0]),
            address_v: Address::from_d3d(s.address[1]),
            border: s.border,
        };
        sample_2d(&sampler, w as i32, h as i32, u, v, &fetch)
    }
}

impl Bindings for Binds<'_> {
    fn constant(&self, slot: u32, index: u32) -> [u32; 4] {
        let Some(Some(cb)) = self.stage.constants.get(slot as usize) else { return [0; 4] };
        let Some(buffer) = self.resources.get(&cb.resource).and_then(Resource::buffer) else { return [0; 4] };
        let at = (cb.first as usize + index as usize) * 16;
        let mut out = [0u32; 4];
        for (i, slot) in out.iter_mut().enumerate() {
            if let Some(bytes) = buffer.get(at + i * 4..at + i * 4 + 4) {
                *slot = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            }
        }
        out
    }

    fn sample(&self, texture: u32, sampler: u32, coord: [f32; 4], lod: Lod, compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        let Some((view, resource)) = self.view(texture) else { return [0.0; 4] };
        let Some(t) = resource.texture() else { return [0.0; 4] };
        let s = self.stage.samplers.get(sampler as usize).copied().flatten().unwrap_or_default();
        let first = view.first_mip.min(t.mips - 1);
        let mips = if view.mips == 0 || view.mips == u32::MAX { t.mips - first } else { view.mips.min(t.mips - first) };
        let lod = match lod {
            Lod::Level(level) => level,
            Lod::Gradient { ddx, ddy, bias } => implicit_lod(view.dimension, ddx, ddy, t.mip_size(first), coord) + bias,
        } + s.mip_bias;
        let (level, next, weight, linear) = mip_levels(&s, lod, mips);
        let a = self.sample_level(view, t, &s, first + level, linear, coord, compare, offset);
        if weight <= 0.0 || next == level {
            return a;
        }
        let b = self.sample_level(view, t, &s, first + next, linear, coord, compare, offset);
        core::array::from_fn(|i| a[i] + (b[i] - a[i]) * weight)
    }

    fn load(&self, texture: u32, coord: [i32; 4], offset: [i32; 3]) -> [u32; 4] {
        let Some((view, resource)) = self.view(texture) else { return [0; 4] };
        match &resource.data {
            Data::Buffer(bytes) => {
                let format = view.format;
                let size = format::size(format).unwrap_or(4) as usize;
                let element = view.first_element as usize + coord[0].max(0) as usize;
                if view.elements != 0 && coord[0] as u32 >= view.elements {
                    return [0; 4];
                }
                bytes.get(element * size..element * size + size).map(|b| format::read(format, b)).unwrap_or([0; 4])
            }
            Data::Texture(t) => {
                let format = view.format_of(t);
                let (x, y) = (coord[0] + offset[0], coord[1] + offset[1]);
                let (slice, z, mip) = match view.dimension {
                    2 => (view.first_slice, 0, coord[1]),
                    3 => (view.first_slice + coord[1].max(0) as u32, 0, coord[2]),
                    5 => (view.first_slice + coord[2].max(0) as u32, 0, coord[3]),
                    6 => (view.first_slice, 0, 0),
                    7 => (view.first_slice + coord[2].max(0) as u32, 0, 0),
                    8 => (0, coord[2] + offset[2], coord[3]),
                    _ => (view.first_slice, 0, coord[3]),
                };
                let y = if matches!(view.dimension, 2 | 3) { 0 } else { y };
                let mip = view.first_mip + mip.max(0) as u32;
                if mip >= t.mips || slice >= t.array {
                    return [0; 4];
                }
                let (w, h, d) = t.mip_size(mip);
                if x < 0 || y < 0 || z < 0 || x as u32 >= w || y as u32 >= h || z as u32 >= d {
                    return [0; 4];
                }
                let subresource = t.subresource(mip, slice);
                if t.is_compressed() {
                    let texels = self.decoded(view.resource, t, mip, subresource);
                    let at = (z as usize * h as usize + y as usize) * w as usize + x as usize;
                    return texels.get(at).copied().unwrap_or([0.0; 4]).map(f32::to_bits);
                }
                let at = t.offset(mip, x as u32, y as u32, z as u32);
                let size = t.element_size();
                t.data.get(subresource).and_then(|data| data.get(at..at + size)).map(|b| format::read(format, b)).unwrap_or([0; 4])
            }
        }
    }

    fn resinfo(&self, texture: u32, mip: u32) -> [f32; 4] {
        let Some((view, resource)) = self.view(texture) else { return [0.0; 4] };
        match &resource.data {
            Data::Buffer(b) => [view.elements.max((b.len() / format::size(view.format).unwrap_or(4) as usize) as u32) as f32, 0.0, 0.0, 0.0],
            Data::Texture(t) => {
                let level = view.first_mip + mip;
                let mips = (t.mips - view.first_mip.min(t.mips)) as f32;
                if level >= t.mips {
                    return [0.0, 0.0, 0.0, mips];
                }
                let (w, h, d) = t.mip_size(level);
                let third = match view.dimension {
                    8 => d as f32,
                    3 | 5 | 7 => if view.slices == 0 { t.array as f32 } else { view.slices as f32 },
                    10 => (t.array / 6) as f32,
                    _ => 0.0,
                };
                let second = if matches!(view.dimension, 2 | 3) { if view.dimension == 3 { third } else { 0.0 } } else { h as f32 };
                [w as f32, second, if view.dimension == 3 { 0.0 } else { third }, mips]
            }
        }
    }
}

/// Where a vertex-shader output component goes among the interpolated
/// values, and what a pixel-shader input reads.
#[derive(Clone, Debug)]
enum PsInput {
    /// From values[index] into v[register].component.
    Value { register: usize, component: usize, index: usize },
    Position { register: usize, mask: u8 },
    FrontFace { register: usize },
    PrimitiveId { register: usize },
    Zero { register: usize, component: usize },
}

fn components(mask: u8) -> impl Iterator<Item = usize> {
    (0..4).filter(move |c| mask & (1 << c) != 0)
}

fn is(name: &str, wanted: &str) -> bool {
    name.eq_ignore_ascii_case(wanted)
}

/// How the pixel shader's inputs come from the vertex shader's outputs,
/// and which values are not interpolated (integers, `nointerpolation`)
/// or interpolated in screen space (`noperspective`).
fn link(vs: &Shader, ps: &Shader) -> (Vec<PsInput>, Vec<bool>, Vec<bool>) {
    let mut inputs = Vec::new();
    let max_register = vs.outputs.iter().map(|o| o.register as usize + 1).max().unwrap_or(0);
    let mut flat = vec![false; max_register * 4];
    let mut linear = vec![false; max_register * 4];
    for input in &ps.inputs {
        let register = input.register as usize;
        if input.system_value == 1 || is(&input.name, "SV_Position") {
            inputs.push(PsInput::Position { register, mask: input.mask });
            continue;
        }
        if input.system_value == 9 || is(&input.name, "SV_IsFrontFace") {
            inputs.push(PsInput::FrontFace { register });
            continue;
        }
        if input.system_value == 7 || is(&input.name, "SV_PrimitiveID") {
            inputs.push(PsInput::PrimitiveId { register });
            continue;
        }
        let source = vs.outputs.iter().find(|o| is(&o.name, &input.name) && o.semantic_index == input.semantic_index);
        // 1 constant; 4, 5, 7 without perspective.
        let mode = ps.interpolation(input.register);
        match source {
            Some(output) => {
                for (to, from) in components(input.mask).zip(components(output.mask)) {
                    let index = output.register as usize * 4 + from;
                    inputs.push(PsInput::Value { register, component: to, index });
                    if input.component_type != 3 || mode == 1 {
                        if let Some(f) = flat.get_mut(index) {
                            *f = true;
                        }
                    } else if matches!(mode, 4 | 5 | 7) {
                        if let Some(l) = linear.get_mut(index) {
                            *l = true;
                        }
                    }
                }
            }
            None => {
                for component in components(input.mask) {
                    inputs.push(PsInput::Zero { register, component });
                }
            }
        }
    }
    (inputs, flat, linear)
}

/// A vertex as a stage's output registers left it: its position (from
/// `position_register`) and every output component, to interpolate.
fn to_vertex(outputs: &[[u32; 4]], position_register: Option<usize>) -> Vertex {
    let position = position_register.and_then(|r| outputs.get(r)).copied().unwrap_or([0; 4]).map(f32::from_bits);
    let values = outputs.iter().flat_map(|o| o.iter().map(|&bits| f32::from_bits(bits))).collect();
    Vertex::new(position, values)
}

/// Run the vertex shader for vertex `id` of instance `instance`.
fn shade_vertex(
    binds: &Binds,
    pipeline: &Pipeline,
    vs: &Shader,
    invocation: &mut Invocation,
    id: u32,
    instance: u32,
    position_register: Option<usize>,
) -> Result<Vertex, String> {
    let resources = binds.resources;
    let layout = pipeline.layout.as_deref().map(Vec::as_slice).unwrap_or(&[]);
    for slot in invocation.inputs.iter_mut() {
        *slot = [0; 4];
    }
    for input in &vs.inputs {
        let register = input.register as usize;
        let value = if input.system_value == 6 || is(&input.name, "SV_VertexID") {
            [id, 0, 0, 0]
        } else if input.system_value == 8 || is(&input.name, "SV_InstanceID") {
            [instance, 0, 0, 0]
        } else {
            let element = layout.iter().find(|e| is(&e.name, &input.name) && e.index == input.semantic_index);
            match element.and_then(|e| Some((e, pipeline.vertex_buffers.get(e.slot as usize)?.as_ref()?))) {
                Some((element, vb)) => {
                    let index = if element.per_instance { instance / element.step_rate.max(1) } else { id };
                    let at = vb.offset as usize + index as usize * vb.stride as usize + element.offset as usize;
                    let size = format::size(element.format).unwrap_or(4) as usize;
                    resources
                        .get(&vb.resource)
                        .and_then(Resource::buffer)
                        .and_then(|b| b.get(at..at + size))
                        .map(|bytes| format::read(element.format, bytes))
                        .unwrap_or([0, 0, 0, 1.0f32.to_bits()])
                }
                None => [0, 0, 0, 1.0f32.to_bits()],
            }
        };
        if let Some(slot) = invocation.inputs.get_mut(register) {
            for (to, from) in components(input.mask).zip(0..4) {
                slot[to] = value[from];
            }
        }
    }
    invocation.discarded = false;
    dxbc::execute(vs, invocation, binds)?;
    Ok(to_vertex(&invocation.outputs, position_register))
}

/// How a geometry shader's inputs come from the vertex shader's outputs:
/// (input register, component, index among a vertex's values).
fn link_gs(vs: &Shader, gs: &Shader) -> Vec<(usize, usize, usize)> {
    let mut links = Vec::new();
    for input in &gs.inputs {
        let source = vs
            .outputs
            .iter()
            .find(|o| is(&o.name, &input.name) && o.semantic_index == input.semantic_index)
            .or_else(|| if input.system_value == 1 { vs.outputs.iter().find(|o| o.system_value == 1) } else { None });
        if let Some(output) = source {
            for (to, from) in components(input.mask).zip(components(output.mask)) {
                links.push((input.register as usize, to, output.register as usize * 4 + from));
            }
        }
    }
    links
}

/// A geometry shader's input primitives, as positions in the index
/// list, for its input primitive (`Shader::input_primitive`) and the
/// draw's topology; none when the topology does not give that primitive.
fn gs_inputs(primitive: u32, topology: u32, list: &[u32]) -> Vec<Vec<usize>> {
    let cut = |i: usize| list[i] == u32::MAX;
    let groups = |size: usize| -> Vec<Vec<usize>> {
        (0..list.len() / size).map(|i| (size * i..size * i + size).collect::<Vec<usize>>()).filter(|g| g.iter().all(|&i| !cut(i))).collect()
    };
    let (triangles, lines, points) = primitives(topology, list);
    match (primitive, topology) {
        (1, 1) => points.into_iter().map(|p| vec![p]).collect(),
        (2, 2 | 3) => lines.into_iter().map(|l| l.to_vec()).collect(),
        (3, 4 | 5) => triangles.into_iter().map(|t| t.to_vec()).collect(),
        (6, 10) => groups(4),
        (6, 11) => (0..list.len().saturating_sub(3)).map(|i| (i..i + 4).collect::<Vec<usize>>()).filter(|g| g.iter().all(|&i| !cut(i))).collect(),
        (7, 12) => groups(6),
        _ => Vec::new(),
    }
}

/// A primitive for the rasterizer.
enum Primitive {
    Triangle([Vertex; 3]),
    Line([Vertex; 2]),
    Point(Vertex),
}

/// The primitives of a strip a geometry shader emitted, in its output
/// topology (1 point list, 3 line strip, 5 triangle strip: odd triangles
/// swap their first two vertices, keeping the winding).
fn strip_primitives(topology: u32, strip: &[Vertex], id: u32, out: &mut Vec<(Primitive, u32)>) {
    match topology {
        1 => out.extend(strip.iter().map(|v| (Primitive::Point(v.clone()), id))),
        3 => out.extend(strip.windows(2).map(|pair| (Primitive::Line([pair[0].clone(), pair[1].clone()]), id))),
        5 => {
            for i in 2..strip.len() {
                let (a, b) = if i % 2 == 0 { (i - 2, i - 1) } else { (i - 1, i - 2) };
                out.push((Primitive::Triangle([strip[a].clone(), strip[b].clone(), strip[i].clone()]), id));
            }
        }
        _ => {}
    }
}

/// A triangle's interpolation anywhere on the screen (the values its
/// neighbouring pixels would have, for derivatives): its vertices in
/// homogeneous window coordinates, inverted. A pixel's barycentrics come
/// as (x, y, 1) times the inverse, normalized: perspective-correct ones;
/// weighted by each vertex's w, the screen-space ones.
struct Plane<'a> {
    inverse: [[f64; 3]; 3],
    w: [f64; 3],
    values: [&'a [f32]; 3],
}

fn invert3(m: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let c = |r0: usize, r1: usize, c0: usize, c1: usize| m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0];
    let cofactor = [
        [c(1, 2, 1, 2), -c(1, 2, 0, 2), c(1, 2, 0, 1)],
        [-c(0, 2, 1, 2), c(0, 2, 0, 2), -c(0, 2, 0, 1)],
        [c(0, 1, 1, 2), -c(0, 1, 0, 2), c(0, 1, 0, 1)],
    ];
    let det = m[0][0] * cofactor[0][0] + m[0][1] * cofactor[0][1] + m[0][2] * cofactor[0][2];
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    // The inverse is the transposed cofactors over the determinant.
    Some(core::array::from_fn(|i| core::array::from_fn(|j| cofactor[j][i] / det)))
}

impl<'a> Plane<'a> {
    fn new(viewport: &Viewport, vertices: [&'a Vertex; 3]) -> Option<Plane<'a>> {
        let vp = viewport;
        let (vx, vy, vw, vh) = (f64::from(vp.x), f64::from(vp.y), f64::from(vp.width), f64::from(vp.height));
        let rows = vertices.map(|v| {
            let [x, y, _, w] = v.position.map(f64::from);
            [vx * w + (x + w) * 0.5 * vw, vy * w + (w - y) * 0.5 * vh, w]
        });
        Some(Plane { inverse: invert3(rows)?, w: vertices.map(|v| f64::from(v.position[3])), values: vertices.map(|v| v.values.as_slice()) })
    }

    /// The values at the centre of pixel (x, y): perspective-correct, in
    /// screen space (`linear`), or the fragment's `own` (`flat`).
    fn values_at(&self, x: i32, y: i32, flat: &[bool], linear: &[bool], own: &[f32], out: &mut Vec<f32>) {
        let s = [f64::from(x) + 0.5, f64::from(y) + 0.5, 1.0];
        let c: [f64; 3] = core::array::from_fn(|j| (0..3).map(|i| s[i] * self.inverse[i][j]).sum());
        let sum: f64 = c.iter().sum();
        out.clear();
        if sum == 0.0 || !sum.is_finite() {
            out.extend_from_slice(own);
            return;
        }
        let perspective = c.map(|v| v / sum);
        let weighted: [f64; 3] = core::array::from_fn(|i| perspective[i] * self.w[i]);
        let total: f64 = weighted.iter().sum();
        let screen = if total == 0.0 { perspective } else { weighted.map(|v| v / total) };
        for (k, &mine) in own.iter().enumerate() {
            let mix = |l: [f64; 3]| (0..3).map(|i| l[i] * f64::from(self.values[i].get(k).copied().unwrap_or(0.0))).sum::<f64>() as f32;
            out.push(if flat.get(k).copied().unwrap_or(false) {
                mine
            } else if linear.get(k).copied().unwrap_or(false) {
                mix(screen)
            } else {
                mix(perspective)
            });
        }
    }
}

/// Set a pixel shader's inputs for a pixel.
#[allow(clippy::too_many_arguments)]
fn fill_ps_inputs(invocation: &mut Invocation, links: &[PsInput], values: &[f32], x: i32, y: i32, z: f32, inv_w: f32, front: bool, primitive: u32) {
    for input in links {
        match *input {
            PsInput::Value { register, component, index } => {
                if let Some(slot) = invocation.inputs.get_mut(register) {
                    slot[component] = values.get(index).copied().unwrap_or(0.0).to_bits();
                }
            }
            PsInput::Position { register, mask } => {
                let p = [x as f32 + 0.5, y as f32 + 0.5, z, inv_w];
                if let Some(slot) = invocation.inputs.get_mut(register) {
                    for c in components(mask) {
                        slot[c] = p[c].to_bits();
                    }
                }
            }
            PsInput::FrontFace { register } => {
                if let Some(slot) = invocation.inputs.get_mut(register) {
                    slot[0] = if front { u32::MAX } else { 0 };
                }
            }
            PsInput::PrimitiveId { register } => {
                if let Some(slot) = invocation.inputs.get_mut(register) {
                    slot[0] = primitive;
                }
            }
            PsInput::Zero { register, component } => {
                if let Some(slot) = invocation.inputs.get_mut(register) {
                    slot[component] = 0;
                }
            }
        }
    }
}

/// The vertex indices of a draw, with u32::MAX for a strip cut.
fn indices(resources: &HashMap<u32, Resource>, pipeline: &Pipeline, call: DrawCall) -> Vec<u32> {
    match call {
        DrawCall::Vertices(count, first, ..) => (first..first.saturating_add(count)).collect(),
        DrawCall::Indexed(count, first, base, ..) => {
            let Some((buffer, format, offset)) = pipeline.index_buffer else { return Vec::new() };
            let Some(bytes) = resources.get(&buffer).and_then(Resource::buffer) else { return Vec::new() };
            let wide = format == format::R32_UINT;
            let size = if wide { 4 } else { 2 };
            (0..count)
                .map(|i| {
                    let at = offset as usize + (first as usize + i as usize) * size;
                    let raw = match bytes.get(at..at + size) {
                        Some(b) if wide => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                        Some(b) => u32::from(u16::from_le_bytes([b[0], b[1]])),
                        None => 0,
                    };
                    let cut = if wide { u32::MAX } else { 0xFFFF };
                    if raw == cut {
                        u32::MAX
                    } else {
                        (raw as i64 + base as i64).max(0) as u32
                    }
                })
                .collect()
        }
    }
}

/// Primitives of a topology, as positions in the index list: triangles
/// (provoking vertex first), lines or points.
fn primitives(topology: u32, list: &[u32]) -> (Vec<[usize; 3]>, Vec<[usize; 2]>, Vec<usize>) {
    let (mut triangles, mut lines, mut points) = (Vec::new(), Vec::new(), Vec::new());
    let cut = |i: usize| list[i] == u32::MAX;
    match topology {
        1 => points.extend((0..list.len()).filter(|&i| !cut(i))),
        2 => lines.extend((0..list.len() / 2).map(|i| [2 * i, 2 * i + 1]).filter(|l| !cut(l[0]) && !cut(l[1]))),
        3 => {
            let mut run = 0;
            for i in 0..list.len() {
                if cut(i) {
                    run = 0;
                    continue;
                }
                if run > 0 {
                    lines.push([i - 1, i]);
                }
                run += 1;
            }
        }
        4 => triangles.extend((0..list.len() / 3).map(|i| [3 * i, 3 * i + 1, 3 * i + 2]).filter(|t| t.iter().all(|&v| !cut(v)))),
        5 => {
            let mut run = 0usize;
            for i in 0..list.len() {
                if cut(i) {
                    run = 0;
                    continue;
                }
                run += 1;
                if run >= 3 {
                    // Odd triangles of a strip swap their first two.
                    if run % 2 == 1 {
                        triangles.push([i - 2, i - 1, i]);
                    } else {
                        triangles.push([i - 1, i - 2, i]);
                    }
                }
            }
        }
        _ => {}
    }
    (triangles, lines, points)
}

/// Where a view writes: the texture, subresource, format.
struct Target {
    view: View,
    texture: Texture,
    subresource: usize,
    mip: u32,
    format: u32,
}

impl Target {
    fn take(resources: &mut HashMap<u32, Resource>, view: &View) -> Option<Target> {
        let resource = resources.get_mut(&view.resource)?;
        let texture = core::mem::take(resource.texture_mut()?);
        let mip = view.first_mip.min(texture.mips.max(1) - 1);
        let subresource = texture.subresource(mip, view.first_slice.min(texture.array.max(1) - 1));
        let format = view.format_of(&texture);
        Some(Target { view: *view, texture, subresource, mip, format })
    }

    fn put_back(self, resources: &mut HashMap<u32, Resource>) {
        if let Some(t) = resources.get_mut(&self.view.resource).and_then(Resource::texture_mut) {
            *t = self.texture;
        }
    }

    fn size(&self) -> (u32, u32) {
        let (w, h, _) = self.texture.mip_size(self.mip);
        (w, h)
    }

    fn texel(&mut self, x: i32, y: i32) -> Option<&mut [u8]> {
        let (w, h) = self.size();
        if x < 0 || y < 0 || x as u32 >= w || y as u32 >= h {
            return None;
        }
        let at = self.texture.offset(self.mip, x as u32, y as u32, 0);
        let size = self.texture.element_size();
        self.texture.data.get_mut(self.subresource)?.get_mut(at..at + size)
    }
}

fn stencil_op(op: u32, value: u8, reference: u8) -> u8 {
    match op {
        2 => 0,
        3 => reference,
        4 => value.saturating_add(1),
        5 => value.saturating_sub(1),
        6 => !value,
        7 => value.wrapping_add(1),
        8 => value.wrapping_sub(1),
        _ => value,
    }
}

/// Run a draw call.
pub fn draw(resources: &mut HashMap<u32, Resource>, pipeline: &Pipeline, call: DrawCall) -> Result<(), String> {
    let Some(vs) = pipeline.vs.shader.clone() else { return Ok(()) };
    let gs = pipeline.gs.shader.clone().filter(|s| s.stage == dxbc::Stage::Geometry);
    let ps = pipeline.ps.shader.clone();
    let list = indices(resources, pipeline, call);
    let (instances, first_instance) = match call {
        DrawCall::Vertices(_, _, n, first) | DrawCall::Indexed(_, _, _, n, first) => (n, first),
    };
    let (triangles, lines, points) = primitives(pipeline.topology, &list);
    let gs_primitives = gs.as_ref().map(|gs| gs_inputs(gs.input_primitive(), pipeline.topology, &list));
    let nothing = match &gs_primitives {
        Some(inputs) => inputs.is_empty(),
        None => triangles.is_empty() && lines.is_empty() && points.is_empty(),
    };
    if nothing {
        return Ok(());
    }
    let position_of = |shader: &Shader| shader.outputs.iter().find(|o| o.system_value == 1 || is(&o.name, "SV_Position")).map(|o| o.register as usize);
    // The stage the rasterizer takes vertices from: the geometry shader's
    // emits when there is one, else the vertex shader's outputs.
    let last: &Shader = gs.as_deref().unwrap_or(&vs);
    let vs_position = position_of(&vs);
    let position_register = position_of(last);
    let gs_links = gs.as_deref().map(|gs| link_gs(&vs, gs)).unwrap_or_default();
    let (links, flat, linear) = ps.as_deref().map(|ps| link(last, ps)).unwrap_or_default();

    // The targets, taken out of the resources while they are drawn into.
    let mut targets: Vec<(usize, Target)> = Vec::new();
    for (i, view) in pipeline.render_targets.iter().enumerate() {
        if let Some(target) = view.as_ref().and_then(|v| Target::take(resources, v)) {
            targets.push((i, target));
        }
    }
    let mut depth = pipeline.depth_stencil.as_ref().and_then(|v| Target::take(resources, v));
    let size = targets.first().map(|t| t.1.size()).or_else(|| depth.as_ref().map(Target::size)).unwrap_or((0, 0));

    let result = (|| -> Result<(), String> {
        let mut setup = Setup::new(Convention::Direct3D, size.0, size.1);
        if let Some(vp) = pipeline.viewports.first() {
            setup.viewport = Viewport { x: vp[0], y: vp[1], width: vp[2], height: vp[3], min_depth: vp[4], max_depth: vp[5] };
            let area = raster::Rect::new(vp[0].floor() as i32, vp[1].floor() as i32, (vp[0] + vp[2]).ceil() as i32, (vp[1] + vp[3]).ceil() as i32);
            setup.clip = setup.clip.intersect(&area);
        }
        let rs = &pipeline.rasterizer;
        if rs.scissor {
            let s = pipeline.scissors.first().copied().unwrap_or([0; 4]);
            setup.clip = setup.clip.intersect(&raster::Rect::new(s[0], s[1], s[2], s[3]));
        }
        setup.cull = match rs.cull {
            2 => Cull::Front,
            3 => Cull::Back,
            _ => Cull::None,
        };
        setup.front_ccw = rs.front_ccw;
        setup.wireframe = rs.wireframe;
        setup.flat = flat.clone();
        setup.linear = linear.clone();

        let ds = pipeline.depth_state;
        let reference = pipeline.stencil_ref as u8;
        let early_depth = ps.as_ref().is_none_or(|ps| !ps.writes_depth() && !ps.uses_discard());
        let mut ps_invocation = ps.as_ref().map(|ps| Invocation::new(ps));
        let vs_binds = Binds::new(resources, &pipeline.vs);
        let gs_binds = Binds::new(resources, &pipeline.gs);
        let ps_binds = Binds::new(resources, &pipeline.ps);
        // A pixel shader taking derivatives runs for the pixel's
        // neighbours in its quad first (helpers, see `dxbc`).
        let derivatives = ps.as_ref().is_some_and(|ps| ps.uses_derivatives());
        let mut neighbour: Vec<f32> = Vec::new();
        let error: core::cell::RefCell<Option<String>> = core::cell::RefCell::new(None);
        let mut primitive_id = 0u32;
        let read_only_depth = depth.as_ref().is_some_and(|d| d.view.flags & 1 != 0);

        // The depth and stencil tests for a fragment; Some(depth) to write.
        let test = |depth: &mut Option<Target>, x: i32, y: i32, z: f32, front: bool, write: bool| -> bool {
            let Some(target) = depth.as_mut() else { return true };
            let format = target.format;
            let Some(texel) = target.texel(x, y) else { return true };
            let ops = if front { ds.front } else { ds.back };
            let mut passed = true;
            let stored_stencil = format::read_stencil(format, texel);
            let stencil_passed = !ds.stencil || comparison(ops.func).test((reference & ds.read_mask) as f32, (stored_stencil & ds.read_mask) as f32);
            let depth_passed = !ds.depth || comparison(ds.depth_func).test(z.clamp(0.0, 1.0), format::read_depth(format, texel));
            if ds.stencil && write {
                let op = if !stencil_passed { ops.fail } else if !depth_passed { ops.depth_fail } else { ops.pass };
                let new = stencil_op(op, stored_stencil, reference);
                let merged = (stored_stencil & !ds.write_mask) | (new & ds.write_mask);
                format::write_stencil(format, merged, texel);
            }
            if !stencil_passed || !depth_passed {
                passed = false;
            }
            if passed && write && ds.depth && ds.depth_write && !read_only_depth {
                format::write_depth(format, z.clamp(0.0, 1.0), texel);
            }
            passed
        };

        let mut shade = |f: &raster::Fragment, primitive: u32, plane: Option<&Plane>, targets: &mut Vec<(usize, Target)>, depth: &mut Option<Target>| {
            if error.borrow().is_some() {
                return;
            }
            if early_depth && !test(depth, f.x, f.y, f.z, f.front, true) {
                return;
            }
            let (Some(ps), Some(invocation)) = (ps.as_deref(), ps_invocation.as_mut()) else { return };
            match plane.filter(|_| derivatives) {
                Some(plane) => {
                    // The other pixels of its 2x2 quad in its row and its
                    // column, run first and recorded.
                    let mut recorded = [Vec::new(), Vec::new()];
                    for (slot, (x, y)) in recorded.iter_mut().zip([(f.x ^ 1, f.y), (f.x, f.y ^ 1)]) {
                        plane.values_at(x, y, &setup.flat, &setup.linear, f.values, &mut neighbour);
                        fill_ps_inputs(invocation, &links, &neighbour, x, y, f.z, f.inv_w, f.front, primitive);
                        invocation.record_derivatives();
                        let _ = dxbc::execute(ps, invocation, &ps_binds);
                        *slot = invocation.take_recorded();
                    }
                    let [x, y] = recorded;
                    let sign = |v: i32| if v & 1 == 0 { 1.0 } else { -1.0 };
                    invocation.use_derivatives(x, y, [sign(f.x), sign(f.y)]);
                }
                None => invocation.no_derivatives(),
            }
            fill_ps_inputs(invocation, &links, f.values, f.x, f.y, f.z, f.inv_w, f.front, primitive);
            invocation.discarded = false;
            invocation.depth = None;
            if let Err(e) = dxbc::execute(ps, invocation, &ps_binds) {
                *error.borrow_mut() = Some(e);
                return;
            }
            if invocation.discarded {
                return;
            }
            let z = invocation.depth.unwrap_or(f.z);
            if !early_depth && !test(depth, f.x, f.y, z, f.front, true) {
                return;
            }
            for output in &ps.outputs {
                let is_target = output.system_value == 64 || is(&output.name, "SV_Target");
                if !is_target {
                    continue;
                }
                let index = output.semantic_index as usize;
                let Some(value) = invocation.outputs.get(output.register as usize).copied() else { continue };
                let Some((_, target)) = targets.iter_mut().find(|(i, _)| *i == index) else { continue };
                let format = target.format;
                let blend = if pipeline.blend.independent { pipeline.blend.targets[index] } else { pipeline.blend.targets[0] };
                let factor = pipeline.blend_factor;
                let Some(texel) = target.texel(f.x, f.y) else { continue };
                if format::is_integer(format) {
                    format::write(format, value, texel);
                } else {
                    let dst = format::read_f32(format, texel);
                    let src = value.map(f32::from_bits);
                    let out = blend.apply(src, dst, factor);
                    format::write_f32(format, out, texel);
                }
            }
        };

        for instance in 0..instances.max(1) {
            let instance_id = first_instance + instance;
            let mut cache: HashMap<u32, Vertex> = HashMap::new();
            let mut vs_invocation = Invocation::new(&vs);
            let mut vertex = |position: usize| -> Result<Vertex, String> {
                let id = list[position];
                if let Some(v) = cache.get(&id) {
                    return Ok(v.clone());
                }
                let v = shade_vertex(&vs_binds, pipeline, &vs, &mut vs_invocation, id, instance_id, vs_position)?;
                cache.insert(id, v.clone());
                Ok(v)
            };
            let mut assembled: Vec<(Primitive, u32)> = Vec::new();
            match (gs.as_deref(), &gs_primitives) {
                (Some(gs), Some(inputs)) => {
                    let mut gs_invocation = Invocation::new(gs);
                    for input in inputs {
                        let vertices = input.iter().map(|&p| vertex(p)).collect::<Result<Vec<Vertex>, String>>()?;
                        for slot in gs_invocation.inputs.iter_mut() {
                            *slot = [0; 4];
                        }
                        let stride = gs_invocation.vertex_stride;
                        for (n, v) in vertices.iter().enumerate() {
                            for &(register, component, index) in &gs_links {
                                if let Some(slot) = gs_invocation.inputs.get_mut(n * stride + register) {
                                    slot[component] = v.values.get(index).copied().unwrap_or(0.0).to_bits();
                                }
                            }
                        }
                        gs_invocation.primitive_id = primitive_id;
                        dxbc::execute(gs, &mut gs_invocation, &gs_binds)?;
                        let emitted = core::mem::take(&mut gs_invocation.emitted);
                        let mut strip: Vec<Vertex> = Vec::new();
                        for item in emitted.into_iter().chain(core::iter::once(None)) {
                            match item {
                                Some(outputs) => strip.push(to_vertex(&outputs, position_register)),
                                None => {
                                    strip_primitives(gs.output_topology(), &strip, primitive_id, &mut assembled);
                                    strip.clear();
                                }
                            }
                        }
                        primitive_id += 1;
                    }
                }
                _ => {
                    for t in &triangles {
                        assembled.push((Primitive::Triangle([vertex(t[0])?, vertex(t[1])?, vertex(t[2])?]), primitive_id));
                        primitive_id += 1;
                    }
                    for l in &lines {
                        assembled.push((Primitive::Line([vertex(l[0])?, vertex(l[1])?]), primitive_id));
                        primitive_id += 1;
                    }
                    for &p in &points {
                        assembled.push((Primitive::Point(vertex(p)?), primitive_id));
                        primitive_id += 1;
                    }
                }
            }
            for (primitive, id) in &assembled {
                let id = *id;
                match primitive {
                    Primitive::Triangle(t) => {
                        let corners = [&t[0], &t[1], &t[2]];
                        let plane = Plane::new(&setup.viewport, corners);
                        raster::triangle(&setup, corners, 0, &mut |f| shade(f, id, plane.as_ref(), &mut targets, &mut depth));
                    }
                    Primitive::Line(l) => raster::line(&setup, &l[0], &l[1], 0, &mut |f| shade(f, id, None, &mut targets, &mut depth)),
                    Primitive::Point(p) => raster::point(&setup, p, 1.0, &mut |f| shade(f, id, None, &mut targets, &mut depth)),
                }
            }
            if let Some(e) = error.borrow_mut().take() {
                return Err(e);
            }
        }
        Ok(())
    })();

    for (_, target) in targets {
        target.put_back(resources);
    }
    if let Some(depth) = depth {
        depth.put_back(resources);
    }
    result
}

/// Fill a render target view with a colour.
pub fn clear_render_target(resources: &mut HashMap<u32, Resource>, view: &View, color: [f32; 4]) {
    let Some(resource) = resources.get_mut(&view.resource) else { return };
    let Some(texture) = resource.texture_mut().filter(|t| !t.is_compressed()) else { return };
    let format = view.format_of(texture);
    let size = texture.element_size();
    let mut texel = vec![0u8; size];
    format::write_f32(format, color, &mut texel);
    let mip = view.first_mip.min(texture.mips.max(1) - 1);
    let slices = if view.slices == 0 || view.slices == u32::MAX { 1 } else { view.slices };
    for slice in view.first_slice..(view.first_slice + slices).min(texture.array) {
        let index = texture.subresource(mip, slice);
        if let Some(data) = texture.data.get_mut(index) {
            for chunk in data.chunks_exact_mut(size) {
                chunk.copy_from_slice(&texel);
            }
        }
    }
}

/// D3D11_CLEAR_DEPTH 1, D3D11_CLEAR_STENCIL 2.
pub fn clear_depth_stencil(resources: &mut HashMap<u32, Resource>, view: &View, flags: u32, depth: f32, stencil: u8) {
    let Some(resource) = resources.get_mut(&view.resource) else { return };
    let Some(texture) = resource.texture_mut() else { return };
    let format = view.format_of(texture);
    let size = texture.element_size();
    let mip = view.first_mip.min(texture.mips.max(1) - 1);
    let slices = if view.slices == 0 || view.slices == u32::MAX { 1 } else { view.slices };
    for slice in view.first_slice..(view.first_slice + slices).min(texture.array) {
        let index = texture.subresource(mip, slice);
        if let Some(data) = texture.data.get_mut(index) {
            for chunk in data.chunks_exact_mut(size) {
                if flags & 1 != 0 {
                    format::write_depth(format, depth, chunk);
                }
                if flags & 2 != 0 {
                    format::write_stencil(format, stencil, chunk);
                }
            }
        }
    }
}

/// The picture in a 2D texture's first level as 0x00RRGGBB, top row first
/// (what Present shows).
pub fn picture(texture: &Texture) -> Vec<u32> {
    let size = texture.element_size();
    let Some(data) = texture.data.first() else { return Vec::new() };
    data.chunks_exact(size)
        .take((texture.width * texture.height) as usize)
        .map(|texel| {
            let c = format::read_f32(texture.format, texel);
            raster::pack_argb(c) & 0xFF_FFFF
        })
        .collect()
}

#[cfg(test)]
mod tests;
