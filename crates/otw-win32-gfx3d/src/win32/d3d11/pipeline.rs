//! Direct3D 11's pipeline on the software rasterizer: resources and views
//! in host memory, the input assembler, the vertex, hull, domain,
//! geometry and pixel shaders run by the DXBC interpreter (`dxbc`), the
//! tessellator (`tessellator`), stream output, rasterization
//! (`win32::raster`) and the output merger (depth and stencil tests,
//! blending, writes in the target's format); and compute shaders
//! (`dispatch`) writing UAVs. Nothing here touches the program's memory:
//! the COM layer (`api`) reads its structures into these.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{collections::HashMap, sync::Arc};

use super::bc;
use super::dxbc::{self, Bindings, Invocation, Lod, Shader};
use super::format;
use super::tessellator::{self, Factors};
pub use crate::win32::raster::texture::implicit_lod;
use crate::win32::raster::{
    self,
    texture::{cube_face, gather_2d, sample_2d, Address, Sampler as RasterSampler},
    Compare, Convention, Cull, Plane, Setup, Vertex, Viewport,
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

/// The most bytes a texture's levels and slices take in all: 512 MiB.
/// They are made at once, from the program's description (16384 x 16384 x
/// 2048 slices was terabytes, #351); past it is E_OUTOFMEMORY.
pub const TEXTURE_LARGEST: u64 = 512 << 20;

impl Texture {
    /// A texture with no data yet: its levels' sizes from its description.
    fn shape(format: u32, width: u32, height: u32, depth: u32, array: u32, mips: u32) -> Self {
        let (width, height, depth, array) = (width.max(1), height.max(1), depth.max(1), array.max(1));
        let full = 32 - width.max(height).max(depth).leading_zeros();
        let mips = if mips == 0 { full } else { mips.min(full) };
        Texture { format, width, height, depth, array, mips, data: Vec::new() }
    }

    /// The bytes a texture of this description takes, all its levels and
    /// slices.
    pub fn bytes_of(format: u32, width: u32, height: u32, depth: u32, array: u32, mips: u32) -> u64 {
        let t = Texture::shape(format, width, height, depth, array, mips);
        let slice: u64 = (0..t.mips).map(|mip| {
            let (w, h, d) = t.mip_elements(mip);
            w as u64 * h as u64 * d as u64 * t.element_size() as u64
        }).sum();
        slice * t.array as u64
    }

    pub fn new(format: u32, width: u32, height: u32, depth: u32, array: u32, mips: u32) -> Self {
        let mut texture = Texture::shape(format, width, height, depth, array, mips);
        let (array, mips) = (texture.array, texture.mips);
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
    /// A planar YUV format's (NV12's) rows include its chroma plane's,
    /// after the luma plane's (#391).
    pub fn mip_elements(&self, mip: u32) -> (u32, u32, u32) {
        let (w, h, d) = self.mip_size(mip);
        let b = self.block();
        (w.div_ceil(b), super::video::rows(self.format, h.div_ceil(b)), d)
    }

    pub fn mip_size(&self, mip: u32) -> (u32, u32, u32) {
        ((self.width >> mip).max(1), (self.height >> mip).max(1), (self.depth >> mip).max(1))
    }

    /// Bytes per element (a texel, or a block).
    pub fn element_size(&self) -> usize {
        bc::block_bytes(self.format)
            .or_else(|| super::video::element_size(self.format))
            .unwrap_or_else(|| format::size(self.format).unwrap_or(4) as usize)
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
    /// The plane a view of `format` reads of a planar video texture
    /// (NV12, P010, P016): the luma plane through a one-channel format
    /// (R8, R16), the chroma plane, half the size, through a two-channel
    /// one (R8G8, R16G16). Its first byte, size in texels, bytes per
    /// texel and per row. None for other textures.
    pub fn plane(&self, format: u32, mip: u32) -> Option<(usize, u32, u32, usize, usize)> {
        if !super::video::is_planar(self.format) {
            return None;
        }
        let (w, h, _) = self.mip_size(mip);
        let luma = self.element_size();
        let row = w as usize * luma;
        if format::size(format).unwrap_or(0) as usize == 2 * luma {
            Some((row * h as usize, w.div_ceil(2), h.div_ceil(2), 2 * luma, row))
        } else {
            Some((0, w, h, luma, row))
        }
    }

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
    /// Bytes stream output wrote into a buffer (its BufferFilledSize,
    /// what DrawAuto draws).
    pub filled: u32,
    /// The hidden counter of an append, consume or counter UAV of it.
    pub counter: u32,
}

impl Resource {
    /// A buffer of `bytes`, bound as `bind` (D3D11_BIND_FLAG).
    pub fn new_buffer(bytes: Vec<u8>, bind: u32, stride: u32) -> Self {
        Resource { data: Data::Buffer(bytes), dimension: 1, usage: 0, bind, cpu_access: 0, misc: 0, stride, samples: 1, filled: 0, counter: 0 }
    }

    /// A texture (dimension 2 1D, 3 2D, 4 3D).
    pub fn new_texture(texture: Texture, dimension: u32) -> Self {
        Resource { data: Data::Texture(texture), dimension, usage: 0, bind: 0, cpu_access: 0, misc: 0, stride: 0, samples: 1, filled: 0, counter: 0 }
    }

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
    /// DSV flags (read-only depth/stencil); a buffer UAV's (1 raw, 2
    /// append, 4 counter) or a BUFFEREX SRV's (1 raw).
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
    /// The most taps an anisotropic filter takes (1 to 16).
    pub max_anisotropy: u32,
}

impl Default for Sampler {
    fn default() -> Self {
        // D3D11's default: linear, clamp.
        Self { filter: 0x15, address: [3, 3, 3], mip_bias: 0.0, compare: 8, border: [1.0; 4], min_lod: f32::MIN, max_lod: f32::MAX, max_anisotropy: 1 }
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
    /// DepthBias (steps of the depth buffer), SlopeScaledDepthBias and
    /// DepthBiasClamp.
    pub depth_bias: i32,
    pub slope_bias: f32,
    pub bias_clamp: f32,
}

impl Default for RasterizerState {
    fn default() -> Self {
        Self { wireframe: false, cull: 3, front_ccw: false, scissor: false, depth_clip: true, depth_bias: 0, slope_bias: 0.0, bias_clamp: 0.0 }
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
        3 => SrcColor,
        4 => InvSrcColor,
        5 => SrcAlpha,
        6 => InvSrcAlpha,
        16 => Src1Color,
        17 => InvSrc1Color,
        18 => Src1Alpha,
        19 => InvSrc1Alpha,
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
    pub shader: Option<Arc<Shader>>,
    /// Per interface slot: the function table of the class instance
    /// bound there (u32::MAX: none) and its data (`this[slot]`).
    pub interfaces: Vec<(u32, [u32; 4])>,
    /// The ID3D11ClassInstance objects *SetShader was given, one per
    /// slot (0: none), for *GetShader.
    pub instances: Vec<u32>,
    pub constants: [Option<ConstantBuffer>; 14],
    pub resources: Vec<Option<View>>,
    pub samplers: [Option<Sampler>; 16],
    /// Tests: the pixel stage draws by the plain paths only (`fast::plain`).
    #[cfg(test)]
    pub plain: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VertexBuffer {
    pub resource: u32,
    pub stride: u32,
    pub offset: u32,
}

/// One entry of a stream output declaration (D3D11_SO_DECLARATION_ENTRY):
/// components `start..start + count` of the output named `name` (None: a
/// gap of `count` components) of stream `stream`, into buffer `slot`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoEntry {
    pub stream: u32,
    pub name: Option<String>,
    pub index: u32,
    pub start: u32,
    pub count: u32,
    pub slot: u32,
}

/// A geometry shader's stream output (CreateGeometryShaderWithStreamOutput):
/// what goes into which buffer, each buffer's vertex stride (0: the
/// declaration's size) and the stream the rasterizer draws (u32::MAX:
/// none).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamOutput {
    pub entries: Vec<SoEntry>,
    pub strides: [u32; 4],
    pub rasterized: u32,
}

impl StreamOutput {
    /// Buffer `slot`'s vertex stride in bytes.
    pub fn stride(&self, slot: u32) -> u32 {
        match self.strides.get(slot as usize) {
            Some(&s) if s != 0 => s,
            _ => self.entries.iter().filter(|e| e.slot == slot).map(|e| e.count * 4).sum(),
        }
    }
}

/// The state a draw uses.
#[derive(Clone, Debug, Default)]
pub struct Pipeline {
    pub topology: u32,
    pub layout: Option<Arc<Vec<InputElement>>>,
    pub vertex_buffers: [Option<VertexBuffer>; 16],
    /// Buffer, format (R16_UINT or R32_UINT), offset.
    pub index_buffer: Option<(u32, u32, u32)>,
    pub vs: Stage,
    /// The tessellation stages: hull and domain shaders, between the
    /// vertex and geometry stages when both are set (and the topology is
    /// a patch list).
    pub hs: Stage,
    pub ds: Stage,
    /// The geometry stage, between the vertex stage and the rasterizer
    /// when it has a shader.
    pub gs: Stage,
    /// The geometry shader's stream output, and the buffers it writes.
    pub stream_output: Option<Arc<StreamOutput>>,
    pub so_targets: [Option<u32>; 4],
    pub ps: Stage,
    /// The compute stage, its UAVs (u#) and the pixel stage's
    /// (OMSetRenderTargetsAndUnorderedAccessViews).
    pub cs: Stage,
    pub cs_uavs: Vec<Option<View>>,
    pub ps_uavs: Vec<Option<View>>,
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
    decoded: core::cell::RefCell<HashMap<(u32, usize), Arc<Vec<[f32; 4]>>>>,
    /// The UAVs (u#), their resources taken out of `resources` while the
    /// shaders write them (see `Uavs`).
    uavs: &'a core::cell::RefCell<Uavs>,
    /// The bound constant buffers' bytes from their first constant on,
    /// and the shader resource views with their resources, looked up
    /// once per draw (a pixel shader reads them for every pixel).
    constants: [Option<&'a [u8]>; 14],
    views: std::borrow::Cow<'a, [BoundView<'a>]>,
    /// (view, sampler) pairs sampled so far, with the level they read when
    /// that is worked out once (`fast::Level`, #1946): the first eight, in
    /// place (a band allocates nothing, #394).
    levels: core::cell::RefCell<[Option<(u32, u32, Option<fast::Level<'a>>)>; 8]>,
}

/// A shader resource view slot and the resource it views (`Binds`).
type BoundView<'a> = Option<(&'a View, &'a Resource)>;

/// UAVs by slot: the view and its resource.
type Uavs = Vec<Option<(View, Resource)>>;

/// Take the resources of `views` out of `resources` (they are written
/// while the shaders run); `put_back` returns them.
fn take_uavs(resources: &mut HashMap<u32, Resource>, views: &[Option<View>]) -> Uavs {
    let mut taken: Uavs = Vec::new();
    for view in views {
        let entry = view.and_then(|view| {
            // A second view of a resource already taken: none.
            if taken.iter().flatten().any(|(v, _)| v.resource == view.resource) {
                return None;
            }
            let resource = resources.get_mut(&view.resource)?;
            Some((view, core::mem::replace(resource, Resource::new_buffer(Vec::new(), 0, 0))))
        });
        taken.push(entry);
    }
    taken
}

fn put_back(resources: &mut HashMap<u32, Resource>, uavs: Uavs) {
    for (view, resource) in uavs.into_iter().flatten() {
        if let Some(slot) = resources.get_mut(&view.resource) {
            *slot = resource;
        }
    }
}

/// A UAV element's (or a typed buffer's) subresource, byte offset and
/// size, for integer coordinates.
fn uav_texel(view: &View, resource: &Resource, coord: [u32; 4]) -> Option<(usize, usize, usize)> {
    match &resource.data {
        Data::Buffer(bytes) => {
            let size = format::size(view.format)? as usize;
            let element = view.first_element as usize + coord[0] as usize;
            if (view.elements != 0 && coord[0] >= view.elements) || (element + 1) * size > bytes.len() {
                return None;
            }
            Some((0, element * size, size))
        }
        Data::Texture(t) => {
            let (x, y, z, slice) = match view.dimension {
                2 => (coord[0], 0, 0, view.first_slice),
                3 => (coord[0], 0, 0, view.first_slice + coord[1]),
                5 => (coord[0], coord[1], 0, view.first_slice + coord[2]),
                8 => (coord[0], coord[1], view.first_slice + coord[2], 0),
                _ => (coord[0], coord[1], 0, view.first_slice),
            };
            let mip = view.first_mip;
            if mip >= t.mips || slice >= t.array {
                return None;
            }
            let (w, h, d) = t.mip_size(mip);
            if x >= w || y >= h || z >= d {
                return None;
            }
            Some((t.subresource(mip, slice), t.offset(mip, x, y, z), t.element_size()))
        }
    }
}

/// The byte a raw or structured view of a buffer starts at: its first
/// element, of 4 bytes (raw) or of the buffer's stride (structured).
fn buffer_base(view: &View, resource: &Resource) -> usize {
    let size = if resource.stride != 0 && view.flags & 1 == 0 { resource.stride } else { 4 };
    view.first_element as usize * size as usize
}

/// How an anisotropic filter samples a footprint: the level of detail of
/// its minor axis, the taps along its major axis (at most `max`), and the
/// major axis in texture coordinates. `ddx`, `ddy` are the coordinates'
/// derivatives, `size` the top level's in texels.
pub fn anisotropy(ddx: [f32; 4], ddy: [f32; 4], size: (u32, u32), max: u32) -> (f32, u32, [f32; 2]) {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let length = |v: [f32; 4]| ((v[0] * w).powi(2) + (v[1] * h).powi(2)).sqrt();
    let (lx, ly) = (length(ddx), length(ddy));
    let (major, minor, axis) = if lx >= ly { (lx, ly, ddx) } else { (ly, lx, ddy) };
    if major.is_nan() || major <= 0.0 {
        return (f32::NEG_INFINITY, 1, [0.0; 2]);
    }
    let max = max.clamp(1, 16) as f32;
    let taps = (major / minor.max(f32::MIN_POSITIVE)).min(max).ceil().max(1.0);
    ((major / taps).log2(), taps as u32, [axis[0], axis[1]])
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
    fn new(resources: &'a HashMap<u32, Resource>, stage: &'a Stage, uavs: &'a core::cell::RefCell<Uavs>) -> Self {
        Self::with_views(resources, stage, uavs, std::borrow::Cow::Owned(Self::views_of(resources, stage)))
    }

    /// The stage's shader resource views with their resources.
    fn views_of(resources: &'a HashMap<u32, Resource>, stage: &'a Stage) -> Vec<BoundView<'a>> {
        stage.resources.iter().map(|v| v.as_ref().and_then(|v| Some((v, resources.get(&v.resource)?)))).collect()
    }

    /// With `views` (`views_of`) looked up already: each band of a split
    /// draw shares its draw's (#394).
    fn with_views(
        resources: &'a HashMap<u32, Resource>,
        stage: &'a Stage,
        uavs: &'a core::cell::RefCell<Uavs>,
        views: std::borrow::Cow<'a, [BoundView<'a>]>,
    ) -> Self {
        let constants = stage.constants.map(|cb| {
            let cb = cb?;
            let buffer = resources.get(&cb.resource).and_then(Resource::buffer)?;
            Some(buffer.get((cb.first as usize).saturating_mul(16)..).unwrap_or(&[]))
        });
        Binds { resources, stage, decoded: core::cell::RefCell::new(HashMap::new()), uavs, constants, views, levels: core::cell::RefCell::new([None; 8]) }
    }

    /// The level a sample of view `texture` through `sampler` reads when
    /// it is the same for every sample (see `sample`'s `lod_unseen`).
    fn level(&self, texture: u32, sampler: u32) -> Option<fast::Level<'a>> {
        if let Some(found) = self.levels.borrow().iter().flatten().find(|l| l.0 == texture && l.1 == sampler) {
            return found.2;
        }
        let level = (|| {
            let (view, resource) = (*self.views.get(texture as usize)?)?;
            let t = resource.texture()?;
            let s = self.stage.samplers.get(sampler as usize).copied().flatten().unwrap_or_default();
            let first = view.first_mip.min(t.mips - 1);
            let mips = if view.mips == 0 || view.mips == u32::MAX { t.mips - first } else { view.mips.min(t.mips - first) };
            let lod_unseen = mips == 1 && s.filter & 0x40 == 0 && (s.filter & 0x4 != 0) == (s.filter & 0x10 != 0);
            if !lod_unseen {
                return None;
            }
            let (level, next, weight, linear) = mip_levels(&s, 0.0 + s.mip_bias, mips);
            if !(weight <= 0.0 || next == level) {
                return None;
            }
            fast::Level::of(self.stage, view, t, &s, first + level, linear)
        })();
        if let Some(free) = self.levels.borrow_mut().iter_mut().find(|l| l.is_none()) {
            *free = Some((texture, sampler, level));
        }
        level
    }

    fn view(&self, slot: u32) -> Option<(&View, &Resource)> {
        *self.views.get(slot as usize)?
    }

    /// A block-compressed subresource as RGBA texels (decoded once per draw).
    fn decoded(&self, resource: u32, t: &Texture, mip: u32, subresource: usize) -> Arc<Vec<[f32; 4]>> {
        if let Some(texels) = self.decoded.borrow().get(&(resource, subresource)) {
            return texels.clone();
        }
        let (w, h, d) = t.mip_size(mip);
        let texels = Arc::new(bc::decode_image(t.format, t.data.get(subresource).map_or(&[][..], Vec::as_slice), w, h, d));
        self.decoded.borrow_mut().insert((resource, subresource), texels.clone());
        texels
    }

    /// Sample one level `mip` (absolute) of a texture view, or gather
    /// component `gather` of the four texels a bilinear sample reads.
    #[allow(clippy::too_many_arguments)]
    fn sample_level(
        &self,
        view: &View,
        t: &Texture,
        s: &Sampler,
        mip: u32,
        linear: bool,
        coord: [f32; 4],
        compare: Option<f32>,
        offset: [i32; 3],
        gather: Option<u32>,
    ) -> [f32; 4] {
        let format = view.format_of(t);
        let mip = mip.min(t.mips - 1);
        let (w, h, d) = t.mip_size(mip);
        // A video texture's view reads one of its planes (#391).
        let planar = t.plane(format, mip);
        let (w, h) = planar.map_or((w, h), |(_, w, h, _, _)| (w, h));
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
        let (base, size, row) = planar.map_or_else(
            || (0, t.element_size(), w as usize * t.element_size()),
            |(base, _, _, size, row)| (base, size, row),
        );
        let plane = row * h as usize;
        let fetch = |x: i32, y: i32| -> [f32; 4] {
            let texel = match &decoded {
                Some(texels) => texels.get((z as usize * h as usize + y as usize) * w as usize + x as usize).copied().unwrap_or([0.0; 4]),
                None => {
                    let at = base + z as usize * plane + y as usize * row + x as usize * size;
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
        match gather {
            Some(channel) => gather_2d(&sampler, w as i32, h as i32, u, v, &fetch).map(|texel| texel[channel as usize & 3]),
            None => sample_2d(&sampler, w as i32, h as i32, u, v, &fetch),
        }
    }
}

impl Bindings for Binds<'_> {
    fn constant(&self, slot: u32, index: u32) -> [u32; 4] {
        let Some(Some(buffer)) = self.constants.get(slot as usize) else { return [0; 4] };
        let at = index as usize * 16;
        if let Some(bytes) = buffer.get(at..at + 16) {
            return core::array::from_fn(|i| u32::from_le_bytes([bytes[4 * i], bytes[4 * i + 1], bytes[4 * i + 2], bytes[4 * i + 3]]));
        }
        let mut out = [0u32; 4];
        for (i, slot) in out.iter_mut().enumerate() {
            if let Some(bytes) = buffer.get(at + i * 4..at + i * 4 + 4) {
                *slot = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            }
        }
        out
    }

    fn sample(&self, texture: u32, sampler: u32, coord: [f32; 4], lod: Lod, compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        if compare.is_none() {
            if let Some(level) = self.level(texture, sampler) {
                return level.sample(coord, offset);
            }
        }
        let Some((view, resource)) = self.view(texture) else { return [0.0; 4] };
        let Some(t) = resource.texture() else { return [0.0; 4] };
        let s = self.stage.samplers.get(sampler as usize).copied().flatten().unwrap_or_default();
        let first = view.first_mip.min(t.mips - 1);
        let mips = if view.mips == 0 || view.mips == u32::MAX { t.mips - first } else { view.mips.min(t.mips - first) };
        // One level, filtered the same way magnified or minified: what the
        // level of detail is cannot change the sample (#1799: two square
        // roots and a logarithm a sample, for nothing).
        let lod_unseen = !fast::plain(self.stage) && mips == 1 && s.filter & 0x40 == 0 && (s.filter & 0x4 != 0) == (s.filter & 0x10 != 0);
        // An anisotropic filter's taps along the footprint's major axis
        // (2D views, with derivatives), each at the minor axis' level.
        let (lod, taps, axis) = match lod {
            _ if lod_unseen => (0.0, 1, [0.0; 2]),
            Lod::Level(level) => (level, 1, [0.0; 2]),
            Lod::Gradient { ddx, ddy, bias } if s.filter & 0x40 != 0 && s.max_anisotropy > 1 && matches!(view.dimension, 4 | 5) => {
                let (w, h, _) = t.mip_size(first);
                let (lod, taps, axis) = anisotropy(ddx, ddy, (w, h), s.max_anisotropy);
                (lod + bias, taps, axis)
            }
            Lod::Gradient { ddx, ddy, bias } => (implicit_lod(view.dimension, ddx, ddy, t.mip_size(first), coord) + bias, 1, [0.0; 2]),
        };
        let lod = lod + s.mip_bias;
        let (level, next, weight, linear) = mip_levels(&s, lod, mips);
        let mut sum = [0.0f32; 4];
        for tap in 0..taps {
            let along = (tap as f32 + 0.5) / taps as f32 - 0.5;
            let mut at = coord;
            at[0] += axis[0] * along;
            at[1] += axis[1] * along;
            let a = self.sample_level(view, t, &s, first + level, linear, at, compare, offset, None);
            let v = if weight <= 0.0 || next == level {
                a
            } else {
                let b = self.sample_level(view, t, &s, first + next, linear, at, compare, offset, None);
                core::array::from_fn(|i| a[i] + (b[i] - a[i]) * weight)
            };
            for i in 0..4 {
                sum[i] += v[i] / taps as f32;
            }
        }
        sum
    }

    fn gather(&self, texture: u32, sampler: u32, coord: [f32; 4], channel: u32, compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        let Some((view, resource)) = self.view(texture) else { return [0.0; 4] };
        let Some(t) = resource.texture() else { return [0.0; 4] };
        let s = self.stage.samplers.get(sampler as usize).copied().flatten().unwrap_or_default();
        self.sample_level(view, t, &s, view.first_mip.min(t.mips - 1), true, coord, compare, offset, Some(channel))
    }

    fn interface(&self, slot: u32) -> (u32, [u32; 4]) {
        self.stage.interfaces.get(slot as usize).copied().unwrap_or((u32::MAX, [0; 4]))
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
                let planar = t.plane(format, mip);
                let (w, h) = planar.map_or((w, h), |(_, w, h, _, _)| (w, h));
                if x < 0 || y < 0 || z < 0 || x as u32 >= w || y as u32 >= h || z as u32 >= d {
                    return [0; 4];
                }
                let subresource = t.subresource(mip, slice);
                if let Some((base, _, _, size, row)) = planar {
                    let at = base + y as usize * row + x as usize * size;
                    return t.data.get(subresource).and_then(|data| data.get(at..at + size)).map(|b| format::read(format, b)).unwrap_or([0; 4]);
                }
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

    fn word(&self, uav: bool, slot: u32, byte: u32) -> u32 {
        let read = |view: &View, resource: &Resource| -> u32 {
            let Data::Buffer(bytes) = &resource.data else { return 0 };
            let at = buffer_base(view, resource) + byte as usize;
            bytes.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        if uav {
            let uavs = self.uavs.borrow();
            uavs.get(slot as usize).and_then(Option::as_ref).map_or(0, |(view, resource)| read(view, resource))
        } else {
            self.view(slot).map_or(0, |(view, resource)| read(view, resource))
        }
    }

    fn set_word(&self, uav: u32, byte: u32, value: u32) {
        let mut uavs = self.uavs.borrow_mut();
        let Some(Some((view, resource))) = uavs.get_mut(uav as usize) else { return };
        let at = buffer_base(view, resource) + byte as usize;
        if let Data::Buffer(bytes) = &mut resource.data {
            if let Some(b) = bytes.get_mut(at..at + 4) {
                b.copy_from_slice(&value.to_le_bytes());
            }
        }
    }

    fn uav_load(&self, uav: u32, coord: [u32; 4]) -> [u32; 4] {
        let uavs = self.uavs.borrow();
        let Some(Some((view, resource))) = uavs.get(uav as usize) else { return [0; 4] };
        let Some((sub, at, size)) = uav_texel(view, resource, coord) else { return [0; 4] };
        let (format, bytes) = match &resource.data {
            Data::Buffer(b) => (view.format, b.get(at..at + size)),
            Data::Texture(t) => (view.format_of(t), t.data.get(sub).and_then(|d| d.get(at..at + size))),
        };
        bytes.map_or([0; 4], |b| format::read(format, b))
    }

    fn uav_store(&self, uav: u32, coord: [u32; 4], value: [u32; 4]) {
        let mut uavs = self.uavs.borrow_mut();
        let Some(Some((view, resource))) = uavs.get_mut(uav as usize) else { return };
        let Some((sub, at, size)) = uav_texel(view, resource, coord) else { return };
        let (format, bytes) = match &mut resource.data {
            Data::Buffer(b) => (view.format, b.get_mut(at..at + size)),
            Data::Texture(t) => (view.format_of(t), t.data.get_mut(sub).and_then(|d| d.get_mut(at..at + size))),
        };
        if let Some(b) = bytes {
            format::write(format, value, b);
        }
    }

    fn counter(&self, uav: u32, up: bool) -> u32 {
        let mut uavs = self.uavs.borrow_mut();
        let Some(Some((_, resource))) = uavs.get_mut(uav as usize) else { return 0 };
        if up {
            resource.counter = resource.counter.wrapping_add(1);
            resource.counter.wrapping_sub(1)
        } else {
            resource.counter = resource.counter.wrapping_sub(1);
            resource.counter
        }
    }

    fn uav_info(&self, uav: u32, mip: u32) -> [f32; 4] {
        let uavs = self.uavs.borrow();
        let Some(Some((view, resource))) = uavs.get(uav as usize) else { return [0.0; 4] };
        match &resource.data {
            Data::Buffer(b) => {
                // Bytes (raw), structures, or elements of the format.
                let raw = view.flags & 1 != 0;
                let size = if raw { 1 } else if resource.stride != 0 { resource.stride } else { format::size(view.format).unwrap_or(4) };
                let count = if view.elements != 0 { view.elements * if raw { 4 } else { 1 } } else { b.len() as u32 / size.max(1) };
                [count as f32, 0.0, 0.0, 0.0]
            }
            Data::Texture(t) => {
                let (w, h, d) = t.mip_size(view.first_mip + mip);
                match view.dimension {
                    2 => [w as f32, 0.0, 0.0, 1.0],
                    3 => [w as f32, view.slices as f32, 0.0, 1.0],
                    5 => [w as f32, h as f32, view.slices as f32, 1.0],
                    8 => [w as f32, h as f32, d as f32, 1.0],
                    _ => [w as f32, h as f32, 0.0, 1.0],
                }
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
                // A video texture's chroma view is its plane's size.
                let (w, h) = t.plane(view.format_of(t), level).map_or((w, h), |(_, w, h, _, _)| (w, h));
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

/// The output register of the pixel shader's SV_Target1, the second source
/// of a dual-source blend (its colour is zero when it writes none).
fn second_source_register(ps: &Shader) -> Option<usize> {
    ps.outputs.iter().find(|o| (o.system_value == 64 || is(&o.name, "SV_Target")) && o.semantic_index == 1).map(|o| o.register as usize)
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

/// `to_vertex` into `vertex`, reusing its values' memory.
fn set_vertex(vertex: &mut Vertex, outputs: &[[u32; 4]], position_register: Option<usize>) {
    vertex.position = position_register.and_then(|r| outputs.get(r)).copied().unwrap_or([0; 4]).map(f32::from_bits);
    vertex.values.clear();
    vertex.values.extend(outputs.iter().flat_map(|o| o.iter().map(|&bits| f32::from_bits(bits))));
}

/// Run the vertex shader for vertex `id` of instance `instance`, into
/// `out` (its values' memory reused).
#[allow(clippy::too_many_arguments)]
fn shade_vertex(
    binds: &Binds,
    pipeline: &Pipeline,
    vs: &Shader,
    invocation: &mut Invocation,
    id: u32,
    instance: u32,
    position_register: Option<usize>,
    out: &mut Vertex,
) -> Result<(), String> {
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
    set_vertex(out, &invocation.outputs, position_register);
    Ok(())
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

/// The rasterizer state's depth bias in `setup` (Direct3D 11's
/// functional spec, "Depth Bias"): DepthBias in steps of the depth
/// buffer (`depth_format`; 24-bit UNORM steps without one), the slope's
/// share, and the clamp.
pub fn set_depth_bias(setup: &mut Setup, rs: &RasterizerState, depth_format: Option<u32>) {
    if rs.depth_bias == 0 && rs.slope_bias == 0.0 {
        return;
    }
    let unit = match depth_format {
        Some(format) => format::depth_bias_unit(format),
        None => Some(1.0 / 16_777_215.0),
    };
    setup.float_bias = unit.is_none();
    setup.depth_bias = rs.depth_bias as f32 * unit.unwrap_or(1.0);
    setup.slope_bias = rs.slope_bias;
    setup.bias_clamp = rs.bias_clamp;
}

/// A line's or point's depth bias: the constant part only.
fn flat_bias(setup: &Setup, vertices: &[&Vertex]) -> f32 {
    if setup.depth_bias == 0.0 {
        return 0.0;
    }
    let largest = vertices.iter().fold(0.0f32, |m, v| m.max(raster::window_depth(setup, v.position).abs()));
    raster::depth_offset(setup, largest, 0.0)
}

/// The viewport's depth range, low to high: where a fragment's depth is
/// clamped before the depth test.
fn depth_range(vp: &Viewport) -> (f32, f32) {
    let (a, b) = (vp.min_depth.clamp(0.0, 1.0), vp.max_depth.clamp(0.0, 1.0));
    (a.min(b), a.max(b))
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
fn strip_primitives(topology: u32, strip: &[Vertex], id: u32, stream: u32, out: &mut Vec<(Primitive, u32, u32)>) {
    match topology {
        1 => out.extend(strip.iter().map(|v| (Primitive::Point(v.clone()), id, stream))),
        3 => out.extend(strip.windows(2).map(|pair| (Primitive::Line([pair[0].clone(), pair[1].clone()]), id, stream))),
        5 => {
            for i in 2..strip.len() {
                let (a, b) = if i % 2 == 0 { (i - 2, i - 1) } else { (i - 1, i - 2) };
                out.push((Primitive::Triangle([strip[a].clone(), strip[b].clone(), strip[i].clone()]), id, stream));
            }
        }
        _ => {}
    }
}

/// Set a pixel shader's inputs for a pixel.
#[allow(clippy::too_many_arguments)]
fn fill_ps_inputs(inputs: &mut [[u32; 4]], links: &[PsInput], values: &[f32], x: i32, y: i32, z: f32, inv_w: f32, front: bool, primitive: u32) {
    for input in links {
        match *input {
            PsInput::Value { register, component, index } => {
                if let Some(slot) = inputs.get_mut(register) {
                    slot[component] = values.get(index).copied().unwrap_or(0.0).to_bits();
                }
            }
            PsInput::Position { register, mask } => {
                let p = [x as f32 + 0.5, y as f32 + 0.5, z, inv_w];
                if let Some(slot) = inputs.get_mut(register) {
                    for c in components(mask) {
                        slot[c] = p[c].to_bits();
                    }
                }
            }
            PsInput::FrontFace { register } => {
                if let Some(slot) = inputs.get_mut(register) {
                    slot[0] = if front { u32::MAX } else { 0 };
                }
            }
            PsInput::PrimitiveId { register } => {
                if let Some(slot) = inputs.get_mut(register) {
                    slot[0] = primitive;
                }
            }
            PsInput::Zero { register, component } => {
                if let Some(slot) = inputs.get_mut(register) {
                    slot[component] = 0;
                }
            }
        }
    }
}

/// The most vertices a draw without an index buffer takes: 16 Mi. Its
/// count is the program's, up to 4 Gi (16 GiB of indices, #351).
pub const DRAW_LARGEST: u32 = 1 << 24;

/// The vertex indices of a draw, with u32::MAX for a strip cut.
fn indices(resources: &HashMap<u32, Resource>, pipeline: &Pipeline, call: DrawCall) -> Vec<u32> {
    match call {
        DrawCall::Vertices(count, first, ..) => (first..first.saturating_add(count.min(DRAW_LARGEST))).collect(),
        DrawCall::Indexed(count, first, base, ..) => {
            let Some((buffer, format, offset)) = pipeline.index_buffer else { return Vec::new() };
            let Some(bytes) = resources.get(&buffer).and_then(Resource::buffer) else { return Vec::new() };
            let wide = format == format::R32_UINT;
            let size = if wide { 4 } else { 2 };
            // No more than the buffer holds (past its end an index reads
            // as 0, and there could be 4 Gi of those).
            let held = (bytes.len().saturating_sub(offset as usize) / size).saturating_sub(first as usize);
            (0..count.min(held.min(u32::MAX as usize) as u32))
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

/// A primitive's vertices, as the last stage before the rasterizer left
/// them (its outputs' bits are each value's `f32::to_bits`).
fn corners(primitive: &Primitive) -> &[Vertex] {
    match primitive {
        Primitive::Triangle(t) => t,
        Primitive::Line(l) => l,
        Primitive::Point(p) => core::slice::from_ref(p),
    }
}

/// A primitive of 3, 2 or 1 vertices.
fn primitive_of(vertices: &[Vertex]) -> Option<Primitive> {
    match vertices {
        [a, b, c] => Some(Primitive::Triangle([a.clone(), b.clone(), c.clone()])),
        [a, b] => Some(Primitive::Line([a.clone(), b.clone()])),
        [a] => Some(Primitive::Point(a.clone())),
        _ => None,
    }
}

/// Run the geometry shader for one input primitive (its instances,
/// dcl_gsinstances, one after another): what it emits becomes primitives
/// of its output topology, each tagged with its stream.
#[allow(clippy::too_many_arguments)]
fn geometry(
    gs: &Shader,
    invocation: &mut Invocation,
    binds: &Binds,
    links: &[(usize, usize, usize)],
    vertices: &[Vertex],
    id: u32,
    position: &dyn Fn(u32) -> Option<usize>,
    out: &mut Vec<(Primitive, u32, u32)>,
) -> Result<(), String> {
    for slot in invocation.inputs.iter_mut() {
        *slot = [0; 4];
    }
    let stride = invocation.vertex_stride;
    for (n, v) in vertices.iter().enumerate() {
        for &(register, component, index) in links {
            if let Some(slot) = invocation.inputs.get_mut(n * stride + register) {
                slot[component] = v.values.get(index).copied().unwrap_or(0.0).to_bits();
            }
        }
    }
    invocation.primitive_id = id;
    for instance in 0..gs.program().gs_instances.max(1) {
        invocation.instance = instance;
        dxbc::execute(gs, invocation, binds)?;
        let emitted = core::mem::take(&mut invocation.emitted);
        let streams = core::mem::take(&mut invocation.streams);
        let mut strips: [Vec<Vertex>; 4] = Default::default();
        for (item, stream) in emitted.into_iter().zip(streams) {
            let s = stream.min(3) as usize;
            match item {
                Some(outputs) => strips[s].push(to_vertex(&outputs, position(stream))),
                None => {
                    strip_primitives(gs.output_topology(), &strips[s], id, stream, out);
                    strips[s].clear();
                }
            }
        }
        for (s, strip) in strips.iter().enumerate() {
            strip_primitives(gs.output_topology(), strip, id, s as u32, out);
        }
    }
    Ok(())
}

/// The tessellation factors in a hull shader's patch constants, as its
/// patch constant signature places them.
fn tess_factors(hs: &Shader, patch: &[[u32; 4]]) -> Factors {
    let mut factors = Factors::default();
    for e in &hs.patch {
        let component = (e.mask.trailing_zeros() as usize).min(3);
        let value = patch.get(e.register as usize).map_or(0.0, |r| f32::from_bits(r[component]));
        let index = e.semantic_index as usize;
        match e.system_value {
            // Quad and triangle edges and insides.
            11 | 13 => {
                if let Some(slot) = factors.edges.get_mut(index) {
                    *slot = value;
                }
            }
            12 | 14 => {
                if let Some(slot) = factors.inside.get_mut(index) {
                    *slot = value;
                }
            }
            // An isoline's detail and density.
            15 => factors.edges[0] = value,
            16 => factors.edges[1] = value,
            _ => {}
        }
    }
    factors
}

/// The hull shader, the tessellator and the domain shader for one patch
/// (`points`: its control points as the vertex shader left them): the
/// domain shader's vertices and the primitives joining them.
#[allow(clippy::too_many_arguments)]
fn tessellate_patch(
    (hs, ds): (&Shader, &Shader),
    (hs_binds, ds_binds): (&Binds, &Binds),
    (hs_inv, ds_inv): (&mut Invocation, &mut Invocation),
    links: &[(usize, usize, usize)],
    points: &[Vertex],
    id: u32,
    position: Option<usize>,
) -> Result<(Vec<Vertex>, Vec<Vec<u32>>), String> {
    let p = hs.program();
    for slot in hs_inv.inputs.iter_mut() {
        *slot = [0; 4];
    }
    let stride = hs_inv.vertex_stride;
    for (n, v) in points.iter().enumerate() {
        for &(register, component, index) in links {
            if let Some(slot) = hs_inv.inputs.get_mut(n * stride + register) {
                slot[component] = v.values.get(index).copied().unwrap_or(0.0).to_bits();
            }
        }
    }
    hs_inv.primitive_id = id;
    // The control point phase, once per output control point (none: the
    // input points pass through).
    let count = if p.output_control_points == 0 { points.len() } else { p.output_control_points as usize };
    let registers = hs.outputs.iter().map(|o| o.register as usize + 1).max().unwrap_or(0);
    let mut control_points = vec![[0u32; 4]; count * registers];
    hs_inv.keep_outputs = false;
    let phase = p.phases.iter().find(|ph| ph.kind == dxbc::op::HS_CONTROL_POINT_PHASE).copied();
    for i in 0..count {
        let out = &mut control_points[i * registers..(i + 1) * registers];
        match phase {
            Some(phase) => {
                hs_inv.control_point = i as u32;
                dxbc::resume(hs, hs_inv, hs_binds, phase.start as usize, true, &mut [])?;
                for (r, slot) in out.iter_mut().enumerate() {
                    *slot = hs_inv.outputs.get(r).copied().unwrap_or_default();
                }
            }
            None => {
                for (r, slot) in out.iter_mut().enumerate() {
                    *slot = hs_inv.inputs.get(i * stride + r).copied().unwrap_or_default();
                }
            }
        }
    }
    // The fork and join phases (each instance) write the patch constants.
    hs_inv.control_points.clone_from(&control_points);
    hs_inv.control_point_stride = registers;
    for o in hs_inv.outputs.iter_mut() {
        *o = [0; 4];
    }
    hs_inv.keep_outputs = true;
    for phase in p.phases.iter().filter(|ph| ph.kind != dxbc::op::HS_CONTROL_POINT_PHASE) {
        for instance in 0..phase.instances.max(1) {
            hs_inv.instance = instance;
            dxbc::resume(hs, hs_inv, hs_binds, phase.start as usize, true, &mut [])?;
        }
    }
    hs_inv.keep_outputs = false;
    let patch = hs_inv.outputs.clone();
    let domain = if p.domain != 0 { p.domain } else { ds.program().domain };
    let t = tessellator::tessellate(domain, p.partitioning, p.output_primitive, &tess_factors(hs, &patch), p.max_tess_factor);
    // The domain shader per point: the control points and patch
    // constants by register.
    let ds_stride = ds_inv.vertex_stride;
    for slot in ds_inv.inputs.iter_mut() {
        *slot = [0; 4];
    }
    for n in 0..count {
        for r in 0..registers.min(ds_stride) {
            if let Some(slot) = ds_inv.inputs.get_mut(n * ds_stride + r) {
                *slot = control_points[n * registers + r];
            }
        }
    }
    for (r, slot) in ds_inv.patch.iter_mut().enumerate() {
        *slot = patch.get(r).copied().unwrap_or_default();
    }
    ds_inv.primitive_id = id;
    let mut vertices = Vec::with_capacity(t.points.len());
    for point in &t.points {
        ds_inv.domain = *point;
        dxbc::execute(ds, ds_inv, ds_binds)?;
        vertices.push(to_vertex(&ds_inv.outputs, position));
    }
    Ok((vertices, t.primitives))
}

/// Stream output: each primitive of a stream the declaration writes, its
/// vertices one after another into the stream's buffers at their filled
/// size. A primitive that does not fit in every one of its stream's
/// buffers is not written, and that stream writes nothing more in this
/// draw (the buffers overflowed).
fn stream_out(so: &StreamOutput, signature: &[dxbc::SignatureElement], buffers: &mut [Option<Resource>], primitives: &[(Primitive, u32, u32)]) {
    let mut overflowed = [false; 4];
    for (primitive, _, stream) in primitives {
        let stream = *stream;
        if overflowed.get(stream as usize).copied().unwrap_or(true) {
            continue;
        }
        let vertices = corners(primitive);
        let slots: Vec<u32> = (0..4u32).filter(|&slot| so.entries.iter().any(|e| e.stream == stream && e.slot == slot)).collect();
        if slots.is_empty() {
            continue;
        }
        let fits = slots.iter().all(|&slot| match buffers.get(slot as usize).and_then(Option::as_ref) {
            Some(Resource { data: Data::Buffer(bytes), filled, .. }) => {
                *filled as usize + vertices.len() * so.stride(slot) as usize <= bytes.len()
            }
            _ => true,
        });
        if !fits {
            overflowed[stream as usize] = true;
            continue;
        }
        for v in vertices {
            for &slot in &slots {
                let stride = so.stride(slot);
                let Some(Some(resource)) = buffers.get_mut(slot as usize) else { continue };
                let base = resource.filled as usize;
                let Data::Buffer(bytes) = &mut resource.data else { continue };
                let mut at = base;
                for entry in so.entries.iter().filter(|e| e.stream == stream && e.slot == slot) {
                    let register = entry.name.as_ref().and_then(|name| {
                        signature.iter().find(|o| is(&o.name, name) && o.semantic_index == entry.index && o.stream == stream).map(|o| o.register as usize)
                    });
                    for c in 0..entry.count as usize {
                        if let Some(register) = register {
                            let value = v.values.get(register * 4 + entry.start as usize + c).copied().unwrap_or(0.0);
                            if let Some(b) = bytes.get_mut(at..at + 4) {
                                b.copy_from_slice(&value.to_bits().to_le_bytes());
                            }
                        }
                        at += 4;
                    }
                }
                resource.filled = (base + stride as usize) as u32;
            }
        }
    }
}

/// CopySubresourceRegion: the `region` (left, top, front, right, bottom,
/// back; None: all) of subresource `src_sub` of `src` to `at` in
/// subresource `dst_sub` of `dst`, for buffers (bytes) and textures
/// (elements: blocks of a block-compressed format), clipped to both. Only
/// the region's bytes are read out first (a copy may stay within one
/// resource), not the whole source resource (#251).
pub fn copy_region(resources: &mut HashMap<u32, Resource>, dst: u32, dst_sub: u32, at: [u32; 3], src: u32, src_sub: u32, region: Option<[u32; 6]>) {
    let (Some(source), Some(target)) = (resources.get(&src), resources.get(&dst)) else { return };
    // Rows to copy: (offset in the destination subresource, bytes of the
    // source subresource).
    let mut rows: Vec<(usize, core::ops::Range<usize>)> = Vec::new();
    let from_data: &[u8] = match (&target.data, &source.data) {
        (Data::Buffer(to), Data::Buffer(from)) => {
            let (left, right) = region.map_or((0, from.len() as u32), |b| (b[0], b[3]));
            let len = (right.saturating_sub(left) as usize).min(from.len().saturating_sub(left as usize));
            let x = at[0] as usize;
            if x + len <= to.len() {
                rows.push((x, left as usize..left as usize + len));
            }
            from
        }
        (Data::Texture(to), Data::Texture(from)) => {
            let (src_mip, _) = from.split(src_sub);
            let (dst_mip, _) = to.split(dst_sub);
            // In elements (blocks of a block-compressed texture).
            let (w, h, d) = from.mip_elements(src_mip);
            let b = from.block();
            let [left, top, front, right, bottom, back] =
                region.map_or([0, 0, 0, w, h, d], |r| [r[0] / b, r[1] / b, r[2], r[3].div_ceil(b), r[4].div_ceil(b), r[5]]);
            let at = [at[0] / b, at[1] / b, at[2]];
            let size = from.element_size();
            if size != to.element_size() || b != to.block() {
                return;
            }
            let (tw, th, td) = to.mip_elements(dst_mip);
            let (Some(from_data), Some(to_len)) = (from.data.get(src_sub as usize), to.data.get(dst_sub as usize).map(Vec::len)) else { return };
            for z in front..back.min(d) {
                for y in top..bottom.min(h) {
                    let (dy, dz) = (at[1] + y - top, at[2] + z - front);
                    if dy >= th || dz >= td {
                        continue;
                    }
                    let columns = (right.min(w).saturating_sub(left)).min(tw.saturating_sub(at[0]));
                    let len = columns as usize * size;
                    let s = from.offset(src_mip, left, y, z);
                    let t = to.offset(dst_mip, at[0], dy, dz);
                    if s + len <= from_data.len() && t + len <= to_len {
                        rows.push((t, s..s + len));
                    }
                }
            }
            from_data
        }
        _ => return,
    };
    let bytes: Vec<u8> = rows.iter().flat_map(|(_, r)| from_data[r.clone()].iter().copied()).collect();
    let Some(to) = resources.get_mut(&dst).and_then(|t| match &mut t.data {
        Data::Buffer(b) => Some(b),
        Data::Texture(t) => t.data.get_mut(dst_sub as usize),
    }) else {
        return;
    };
    let mut next = 0;
    for (t, r) in rows {
        let len = r.len();
        to[t..t + len].copy_from_slice(&bytes[next..next + len]);
        next += len;
    }
}

/// Run a draw call.
/// What a draw's pixel stage needs, the same for each band of rows it is
/// drawn in.
struct PixelStage<'a> {
    pipeline: &'a Pipeline,
    resources: &'a HashMap<u32, Resource>,
    ps: Option<&'a Shader>,
    links: &'a [PsInput],
    setup: &'a Setup,
}

/// Rows `y0..y1` of a target's subresource (all of them, or one band),
/// written by one thread.
struct Rows<'a> {
    index: usize,
    format: u32,
    /// The format is read and written as integers (`format::is_integer`,
    /// looked up once, not for every pixel).
    integer: bool,
    data: &'a mut [u8],
    y0: i32,
    y1: i32,
    width: i32,
    pitch: usize,
    size: usize,
}

impl Rows<'_> {
    fn texel(&mut self, x: i32, y: i32) -> Option<&mut [u8]> {
        if x < 0 || x >= self.width || y < self.y0 || y >= self.y1 {
            return None;
        }
        let at = (y - self.y0) as usize * self.pitch + x as usize * self.size;
        self.data.get_mut(at..at + self.size)
    }
}

impl Target {
    /// The rows of its subresource, all of them (`bands` empty) or split
    /// into `bands` (each `y0..y1`, in order, not overlapping).
    fn rows(&mut self, index: usize, bands: &[(i32, i32)]) -> Vec<Rows<'_>> {
        let (width, height) = self.size();
        let pitch = self.texture.row_pitch(self.mip);
        let size = self.texture.element_size();
        let format = self.format;
        let Some(data) = self.texture.data.get_mut(self.subresource) else { return Vec::new() };
        let whole = [(0, height as i32)];
        let bands = if bands.is_empty() { &whole[..] } else { bands };
        let mut rest: &mut [u8] = data;
        let mut at = 0i32;
        let mut rows = Vec::new();
        for &(y0, y1) in bands {
            let y0 = y0.clamp(at, height as i32);
            let y1 = y1.clamp(y0, height as i32);
            let skip = ((y0 - at) as usize * pitch).min(rest.len());
            let take = ((y1 - y0) as usize * pitch).min(rest.len() - skip);
            let (head, tail) = core::mem::take(&mut rest).split_at_mut(skip + take);
            rest = tail;
            at = y1;
            rows.push(Rows { index, format, integer: format::is_integer(format), data: &mut head[skip..], y0, y1, width: width as i32, pitch, size });
        }
        rows
    }
}

/// The fewest pixels (as the primitives' boxes count them) a draw covers
/// for its pixel stage to be split across the processors. (#382: at 16K,
/// a fifth of the time Firefox's GPU process drew went to draws below it,
/// on one processor, 2.3 ms each on average.)
const PARALLEL_PIXELS: i64 = 4 * 1024;

/// Bands per processor a split draw is cut into: they are taken as
/// processors come free, so a band that costs more than its estimate
/// is made up for by the others.
const BANDS_PER_THREAD: usize = 4;

/// The fewest rows in a band: a pair, the rows of a 2x2 quad.
const BAND_ROWS: i32 = 2;

/// The rows `y0..y1` of `setup.clip` a primitive may cover, and the width
/// of its box on them, both a pixel wider on every side than it can be;
/// None if it lies outside the clip rectangle. One crossing w = 0 (or
/// with a corner not a number) may cover all of it.
fn screen_box(setup: &Setup, primitive: &Primitive) -> Option<(i32, i32, i64)> {
    let clip = setup.clip;
    if clip.is_empty() {
        return None;
    }
    let corners = corners(primitive);
    let all = Some((clip.y0, clip.y1, (clip.x1 - clip.x0) as i64));
    let vp = &setup.viewport;
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for v in corners {
        let w = v.position[3];
        if !(w > 0.0) {
            return all;
        }
        let x = vp.x + (v.position[0] / w + 1.0) * 0.5 * vp.width;
        let y = vp.y + (1.0 - v.position[1] / w) * 0.5 * vp.height;
        if !x.is_finite() || !y.is_finite() {
            return all;
        }
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    let (x0, y0) = (x0.floor() as i64 - 1, y0.floor() as i64 - 1);
    let (x1, y1) = (x1.ceil() as i64 + 2, y1.ceil() as i64 + 2);
    let (x0, x1) = (x0.max(clip.x0 as i64), x1.min(clip.x1 as i64));
    let (y0, y1) = (y0.max(clip.y0 as i64), y1.min(clip.y1 as i64));
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    Some((y0 as i32, y1 as i32, x1 - x0))
}

/// How much of a draw lies on each row of `clip`: the widths of its
/// primitives' boxes (`screen_box`) summed, row by row.
fn row_weights(clip: raster::Rect, boxes: &[Option<(i32, i32, i64)>]) -> Vec<i64> {
    let rows = (clip.y1 - clip.y0).max(0) as usize;
    let mut change = vec![0i64; rows + 1];
    for &(y0, y1, width) in boxes.iter().flatten() {
        change[(y0 - clip.y0).clamp(0, rows as i32) as usize] += width;
        change[(y1 - clip.y0).clamp(0, rows as i32) as usize] -= width;
    }
    let mut weight = 0;
    change[..rows]
        .iter()
        .map(|c| {
            weight += c;
            weight
        })
        .collect()
}

/// The bands of rows of `clip` a draw is split into for `threads`
/// processors, from how much of it lies on each row (`row_weights`):
/// none (draw it on this thread) for a small draw or one processor.
/// The bands cover only the rows the draw touches, about the same weight
/// each, cut between pairs of rows (a 2x2 quad stays in one band). (#382:
/// bands of equal height over the whole target left 43% of the threads'
/// time waiting for the last band: WebRender's draws into a 2048x2048
/// texture cache or a 1280x946 frame cover a part of it.)
fn bands(clip: raster::Rect, weights: &[i64], threads: usize) -> Vec<(i32, i32)> {
    let total: i64 = weights.iter().sum();
    if threads <= 1 || total < PARALLEL_PIXELS {
        return Vec::new();
    }
    let (Some(first), Some(last)) = (weights.iter().position(|&w| w > 0), weights.iter().rposition(|&w| w > 0)) else { return Vec::new() };
    let (from, to) = (clip.y0 + first as i32, clip.y0 + last as i32 + 1);
    if to - from < 2 * BAND_ROWS {
        return Vec::new();
    }
    let count = (threads * BANDS_PER_THREAD).min(((to - from) / BAND_ROWS) as usize) as i64;
    let mut out = Vec::new();
    let (mut start, mut run, mut next) = (from, 0i64, 1i64);
    for y in from..to {
        run += weights[(y - clip.y0) as usize];
        let end = y + 1;
        // The next cut: where the weight so far passes next/count of it.
        if next < count && run * count >= total * next && end.rem_euclid(2) == 0 && end - start >= BAND_ROWS && to - end >= BAND_ROWS {
            out.push((start, end));
            start = end;
            while next < count && run * count >= total * next {
                next += 1;
            }
        }
    }
    out.push((start, to));
    out
}

/// The pixel stage and output merger of a draw: `primitives` rasterized,
/// each fragment depth and stencil tested, shaded, and blended into the
/// targets. A big draw without pixel-shader UAVs is split into bands of
/// rows, one processor each (#255): a pixel lies in one band, and each
/// band takes the primitives in order, so every pixel sees the same
/// writes in the same order as on one processor. (A WebRender frame of
/// Firefox's GPU process took longer than the 10 s the browser waits
/// for its compositor on one.)
fn shade_pixels(
    stage: &PixelStage,
    primitives: &[(Primitive, u32)],
    uavs: &core::cell::RefCell<Uavs>,
    targets: &mut [(usize, Target)],
    depth: &mut Option<Target>,
    threads: usize,
) -> Result<super::stats::Pixels, String> {
    use super::stats::{Alone, Part, Pixels, Split};
    if primitives.is_empty() {
        return Ok(Pixels::None);
    }
    let has_uavs = uavs.borrow().iter().any(Option::is_some);
    let mut alone = Alone::Uavs;
    let mut boxes: Vec<Option<(i32, i32, i64)>> = Vec::new();
    let bands = if has_uavs || stage.ps.is_none() {
        Vec::new()
    } else {
        boxes = primitives.iter().map(|(p, _)| screen_box(stage.setup, p)).collect();
        let weights = row_weights(stage.setup.clip, &boxes);
        alone = if threads <= 1 {
            Alone::OneCpu
        } else if weights.iter().sum::<i64>() < PARALLEL_PIXELS {
            Alone::Small
        } else {
            Alone::FewRows
        };
        bands(stage.setup.clip, &weights, threads)
    };
    // The pixel shader's views, looked up once for every band.
    let views = Binds::views_of(stage.resources, &stage.pipeline.ps);
    if bands.is_empty() {
        let started = std::time::Instant::now();
        let mut rows: Vec<Rows> = targets.iter_mut().flat_map(|(i, t)| t.rows(*i, &[])).collect();
        let mut depth_rows = depth.as_mut().and_then(|d| d.rows(0, &[]).pop());
        shade_band(stage, primitives, None, stage.setup.clip, uavs, &views, &mut rows, &mut depth_rows)?;
        return Ok(Pixels::Alone(alone, started.elapsed().as_micros() as u64));
    }
    // Each target's rows, band by band.
    let mut per_target: Vec<_> = targets.iter_mut().map(|(i, t)| t.rows(*i, &bands).into_iter()).collect();
    let mut depth_bands = depth.as_mut().map(|d| d.rows(0, &bands).into_iter());
    let parts: Vec<std::sync::Mutex<Option<(Vec<Rows>, Option<Rows>)>>> = bands
        .iter()
        .map(|_| {
            let rows: Vec<Rows> = per_target.iter_mut().filter_map(Iterator::next).collect();
            let depth_rows = depth_bands.as_mut().and_then(Iterator::next);
            std::sync::Mutex::new(Some((rows, depth_rows)))
        })
        .collect();
    let failed: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let stats = super::stats::on();
    let timed: std::sync::Mutex<Vec<Part>> = std::sync::Mutex::new(if stats { Vec::with_capacity(parts.len()) } else { Vec::new() });
    let started = std::time::Instant::now();
    let shared = crate::platform::parallel::run(parts.len(), &|i| {
        let Some((mut rows, mut depth_rows)) = parts[i].lock().unwrap_or_else(|p| p.into_inner()).take() else { return };
        let _doing = std::doing("d3d11 pixels");
        let start = if stats { started.elapsed().as_micros() as u64 } else { 0 };
        let clip = raster::Rect::new(stage.setup.clip.x0, bands[i].0, stage.setup.clip.x1, bands[i].1);
        let none = core::cell::RefCell::new(Vec::new());
        if let Err(e) = shade_band(stage, primitives, Some(&boxes), clip, &none, &views, &mut rows, &mut depth_rows) {
            failed.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert(e);
        }
        if stats {
            let thread = super::stats::thread_key();
            let end = started.elapsed().as_micros() as u64;
            timed.lock().unwrap_or_else(|p| p.into_inner()).push(Part { thread, start, end });
        }
    });
    let us = started.elapsed().as_micros() as u64;
    let ms = us / 1000;
    if !shared && crate::kernel::lock::long_wait_threshold().is_some_and(|t| ms >= t) {
        eprintln!("[d3d] a pixel stage of {} bands ran on its own thread alone ({ms} ms): no helpers", parts.len());
    }
    let failed = failed.lock().unwrap_or_else(|p| p.into_inner()).take();
    match failed {
        Some(e) => Err(e),
        None if !shared => Ok(Pixels::Alone(Alone::OneCpu, us)),
        None => Ok(Pixels::Split(Split::of(&timed.into_inner().unwrap_or_else(|p| p.into_inner()), us, threads.min(parts.len())))),
    }
}

/// What a band of a pixel stage works in: its set-up, the pixel shader's
/// registers, the quads it gathers, its lists. Kept for the next band,
/// of this draw or a later one, on any thread (#394: a split draw's 16
/// bands made about 30 heap allocations each, made anew every band; on
/// the bare-metal kernel each takes the heap's one lock).
#[derive(Default)]
struct BandScratch {
    setup: Option<Setup>,
    invocation: Option<Invocation>,
    quad: Option<dxbc::Quad>,
    quads: Option<raster::quads::Quads>,
    neighbour: Vec<f32>,
    helper_values: Vec<f32>,
    colour_outputs: Vec<(usize, usize)>,
}

/// The band scratches not in use (at most `SPARE_SCRATCHES`: as many as
/// bands shade at once).
#[cfg(not(test))]
static SPARE_SCRATCH: std::sync::Mutex<Vec<Box<BandScratch>>> = std::sync::Mutex::new(Vec::new());
// Tests: each thread's own, so that the tests counting a draw's
// allocations count only its own (with one pool for every thread, a
// scratch another test's draw had just taken was made anew, and grown
// for its shader: 6.225 allocations an instance, #937, #1799).
#[cfg(test)]
thread_local! {
    static SPARE_SCRATCH: core::cell::RefCell<Vec<Box<BandScratch>>> = const { core::cell::RefCell::new(Vec::new()) };
}
const SPARE_SCRATCHES: usize = 64;

impl BandScratch {
    /// The spare scratches.
    fn spare<R>(f: impl FnOnce(&mut Vec<Box<BandScratch>>) -> R) -> R {
        #[cfg(not(test))]
        return f(&mut SPARE_SCRATCH.lock().unwrap_or_else(|p| p.into_inner()));
        #[cfg(test)]
        SPARE_SCRATCH.with(|spare| f(&mut spare.borrow_mut()))
    }

    /// A scratch not in use, or a new one.
    fn lend() -> Box<BandScratch> {
        Self::spare(|spare| spare.pop()).unwrap_or_default()
    }

    /// Done with: kept for the next band.
    fn give_back(scratch: Box<BandScratch>) {
        Self::spare(|spare| {
            if spare.len() < SPARE_SCRATCHES {
                spare.push(scratch);
            }
        });
    }

    /// `setup`, in this scratch's lists.
    fn setup(&mut self, setup: &Setup) -> Setup {
        match self.setup.take() {
            Some(mut kept) => {
                let (mut flat, mut linear) = (core::mem::take(&mut kept.flat), core::mem::take(&mut kept.linear));
                flat.clone_from(&setup.flat);
                linear.clone_from(&setup.linear);
                Setup { flat, linear, ..*setup }
            }
            None => setup.clone(),
        }
    }
}

/// Rasterize `primitives` within `clip` (a band of rows, or all of the
/// draw's) into `targets` and `depth`. With `boxes` (each primitive's
/// `screen_box`), a primitive whose box misses the band's rows is passed
/// over without being set up. `views`: the pixel shader's
/// (`Binds::views_of`).
#[allow(clippy::too_many_arguments)]
fn shade_band(
    stage: &PixelStage,
    primitives: &[(Primitive, u32)],
    boxes: Option<&[Option<(i32, i32, i64)>]>,
    clip: raster::Rect,
    uavs: &core::cell::RefCell<Uavs>,
    views: &[BoundView],
    targets: &mut [Rows],
    depth: &mut Option<Rows>,
) -> Result<(), String> {
    #[cfg(test)]
    {
        let (result, made) = crate::kernel::sized::TestHeap::counted(|| shade_band_counted(stage, primitives, boxes, clip, uavs, views, targets, depth));
        BAND_ALLOCATIONS.with(|bands| bands.borrow_mut().push(made));
        result
    }
    #[cfg(not(test))]
    shade_band_counted(stage, primitives, boxes, clip, uavs, views, targets, depth)
}

#[cfg(test)]
thread_local! {
    /// Tests: the heap allocations of each band this thread shaded.
    static BAND_ALLOCATIONS: core::cell::RefCell<Vec<u64>> = const { core::cell::RefCell::new(Vec::new()) };
}

/// Tests: the heap allocations of the bands this thread shaded since the
/// last call.
#[cfg(test)]
fn band_allocations() -> Vec<u64> {
    BAND_ALLOCATIONS.with(|bands| core::mem::take(&mut *bands.borrow_mut()))
}

#[allow(clippy::too_many_arguments)]
fn shade_band_counted(
    stage: &PixelStage,
    primitives: &[(Primitive, u32)],
    boxes: Option<&[Option<(i32, i32, i64)>]>,
    clip: raster::Rect,
    uavs: &core::cell::RefCell<Uavs>,
    views: &[BoundView],
    targets: &mut [Rows],
    depth: &mut Option<Rows>,
) -> Result<(), String> {
    let pipeline = stage.pipeline;
    let ps = stage.ps;
    let links = stage.links;
    let mut scratch = BandScratch::lend();
    let mut setup = scratch.setup(stage.setup);
    setup.clip = setup.clip.intersect(&clip);
    let ds_state = pipeline.depth_state;
    let reference = pipeline.stencil_ref as u8;
    // The depth and stencil tests before the pixel shader or after it
    // (#333): a shader with UAVs runs, and writes them, for pixels that
    // then fail, unless it declares [earlydepthstencil].
    let early_depth = ps.is_none_or(|ps| ps.early_depth());
    let mut ps_invocation = ps.map(|ps| match scratch.invocation.take() {
        Some(mut kept) => {
            kept.reset(ps);
            kept
        }
        None => Invocation::new(ps),
    });
    let ps_binds = Binds::with_views(stage.resources, &pipeline.ps, uavs, std::borrow::Cow::Borrowed(views));
    // A pixel shader taking derivatives runs for the pixel's
    // neighbours in its quad first (helpers, see `dxbc`).
    let derivatives = ps.is_some_and(|ps| ps.uses_derivatives());
    let mut neighbour: Vec<f32> = core::mem::take(&mut scratch.neighbour);
    let error: core::cell::RefCell<Option<String>> = core::cell::RefCell::new(None);
    let read_only_depth = pipeline.depth_stencil.as_ref().is_some_and(|d| d.flags & 1 != 0);

    // The depth and stencil tests for a fragment; Some(depth) to write.
    let depth_range = depth_range(&setup.viewport);
    let test = |depth: &mut Option<Rows>, x: i32, y: i32, z: f32, front: bool, write: bool| -> bool {
        let Some(target) = depth.as_mut() else { return true };
        let format = target.format;
        let Some(texel) = target.texel(x, y) else { return true };
        let ops = if front { ds_state.front } else { ds_state.back };
        let mut passed = true;
        let stored_stencil = format::read_stencil(format, texel);
        let stencil_passed = !ds_state.stencil || comparison(ops.func).test((reference & ds_state.read_mask) as f32, (stored_stencil & ds_state.read_mask) as f32);
        // The depth clamped to the viewport's range (a bias may have
        // moved it out).
        let z = z.clamp(depth_range.0, depth_range.1);
        let depth_passed = !ds_state.depth || comparison(ds_state.depth_func).test(z, format::read_depth(format, texel));
        if ds_state.stencil && write {
            let op = if !stencil_passed { ops.fail } else if !depth_passed { ops.depth_fail } else { ops.pass };
            let new = stencil_op(op, stored_stencil, reference);
            let merged = (stored_stencil & !ds_state.write_mask) | (new & ds_state.write_mask);
            format::write_stencil(format, merged, texel);
        }
        if !stencil_passed || !depth_passed {
            passed = false;
        }
        if passed && write && ds_state.depth && ds_state.depth_write && !read_only_depth {
            format::write_depth(format, z, texel);
        }
        passed
    };

    // The pixel shader's colour outputs (SV_Target): register and index.
    let mut colour_outputs: Vec<(usize, usize)> = core::mem::take(&mut scratch.colour_outputs);
    colour_outputs.clear();
    if let Some(ps) = ps {
        colour_outputs.extend(ps.outputs.iter().filter(|o| o.system_value == 64 || is(&o.name, "SV_Target")).map(|o| (o.register as usize, o.semantic_index as usize)));
    }
    // Dual-source blending: SV_Target1 is the second colour of target 0's
    // blend, not a colour for target 1. Its register, found once for the
    // band (#1799: by name, for every pixel).
    let dual = pipeline.blend.targets[0].dual_source();
    let second = ps.filter(|_| dual).and_then(second_source_register);
    // The late depth test and the blend of a shaded pixel's outputs.
    let output = |outputs: &[[u32; 4]], z: f32, x: i32, y: i32, front: bool, targets: &mut [Rows], depth: &mut Option<Rows>| {
        if ps.is_none() {
            return;
        }
        if !early_depth && !test(depth, x, y, z, front, true) {
            return;
        }
        let src1 = if dual { second.and_then(|r| outputs.get(r)).map_or([0.0; 4], |v| v.map(f32::from_bits)) } else { [0.0; 4] };
        for &(register, index) in &colour_outputs {
            if dual && index != 0 {
                continue;
            }
            let Some(value) = outputs.get(register).copied() else { continue };
            let Some(target) = targets.iter_mut().find(|t| t.index == index) else { continue };
            let format = target.format;
            let integer = target.integer;
            let blend = if pipeline.blend.independent { pipeline.blend.targets[index] } else { pipeline.blend.targets[0] };
            let factor = pipeline.blend_factor;
            let Some(texel) = target.texel(x, y) else { continue };
            if integer {
                format::write(format, value, texel);
            } else {
                let dst = format::read_f32(format, texel);
                let src = value.map(f32::from_bits);
                let out = blend.apply_dual(src, src1, dst, factor);
                format::write_f32(format, out, texel);
            }
        }
    };

    // A pixel at a time (a program `dxbc::quad` does not run).
    let mut shade = |f: &raster::Fragment, primitive: u32, plane: Option<&Plane>, targets: &mut [Rows], depth: &mut Option<Rows>| {
        if error.borrow().is_some() {
            return;
        }
        if early_depth && !test(depth, f.x, f.y, f.z, f.front, true) {
            return;
        }
        let (Some(ps), Some(invocation)) = (ps, ps_invocation.as_mut()) else { return };
        match plane.filter(|_| derivatives) {
            Some(plane) => {
                // The other pixels of its 2x2 quad in its row and its
                // column, run first and recorded.
                let mut recorded = [Vec::new(), Vec::new()];
                for (slot, (x, y)) in recorded.iter_mut().zip([(f.x ^ 1, f.y), (f.x, f.y ^ 1)]) {
                    plane.values_at(x, y, &setup.flat, &setup.linear, f.values, &mut neighbour);
                    fill_ps_inputs(&mut invocation.inputs, links, &neighbour, x, y, f.z, f.inv_w, f.front, primitive);
                    invocation.record_derivatives();
                    let _ = dxbc::execute_helper(ps, invocation, &ps_binds);
                    *slot = invocation.take_recorded();
                }
                let [x, y] = recorded;
                let sign = |v: i32| if v & 1 == 0 { 1.0 } else { -1.0 };
                invocation.use_derivatives(x, y, [sign(f.x), sign(f.y)]);
            }
            None => invocation.no_derivatives(),
        }
        fill_ps_inputs(&mut invocation.inputs, links, f.values, f.x, f.y, f.z, f.inv_w, f.front, primitive);
        invocation.discarded = false;
        invocation.depth = None;
        if let Err(e) = dxbc::execute(ps, invocation, &ps_binds) {
            *error.borrow_mut() = Some(e);
            return;
        }
        if invocation.discarded {
            return;
        }
        output(&invocation.outputs, invocation.depth.unwrap_or(f.z), f.x, f.y, f.front, targets, depth);
    };

    // A 2x2 quad at a time (#293): the fragments of a pair of rows are
    // gathered by quad, then each quad runs its four lanes in lockstep;
    // its pixels outside the primitive are helpers when the program takes
    // derivatives, their inputs where the primitive's plane puts them.
    let mut quad = ps.filter(|ps| ps.runs_quads()).map(|ps| match scratch.quad.take() {
        Some(mut kept) => {
            kept.reset(ps);
            kept
        }
        None => dxbc::Quad::new(ps),
    });
    if let Some(quad) = quad.as_mut() {
        quad.plain = fast::plain(&pipeline.ps);
    }
    let by_quads = quad.is_some();
    let mut pending = match scratch.quads.take() {
        Some(mut kept) => {
            kept.reset(setup.clip);
            kept
        }
        None => raster::quads::Quads::new(setup.clip),
    };
    let mut helper_values: Vec<f32> = core::mem::take(&mut scratch.helper_values);
    let mut run_quads = |pending: &mut raster::quads::Quads, primitive: u32, plane: Option<&Plane>, targets: &mut [Rows], depth: &mut Option<Rows>| {
        let (Some(ps), Some(quad)) = (ps, quad.as_mut()) else { return pending.clear() };
        let with_helpers = derivatives && plane.is_some();
        let y0 = pending.pair * 2;
        for k in 0..pending.quads.len() {
            if error.borrow().is_some() {
                break;
            }
            let (qx, lanes) = pending.quads[k];
            let x0 = qx * 2;
            let pixels = (0..4).filter(|&l| lanes[l] != u32::MAX).fold(0u8, |bits, l| bits | 1 << l);
            let Some(first) = lanes.iter().find(|&&i| i != u32::MAX).map(|&i| pending.fragment(i)) else { continue };
            for l in 0..4 {
                let (x, y) = (x0 + (l as i32 & 1), y0 + (l as i32 >> 1));
                if lanes[l] != u32::MAX {
                    let fr = pending.fragment(lanes[l]);
                    fill_ps_inputs(&mut quad.inputs[l], links, pending.values(lanes[l]), x, y, fr.z, fr.inv_w, fr.front, primitive);
                } else if let Some(plane) = plane.filter(|_| with_helpers) {
                    plane.values_at(x, y, &setup.flat, &setup.linear, pending.values(first.index), &mut helper_values);
                    fill_ps_inputs(&mut quad.inputs[l], links, &helper_values, x, y, first.z, first.inv_w, first.front, primitive);
                }
            }
            if let Err(e) = dxbc::execute_quad(ps, quad, &ps_binds, dxbc::Lanes4 { pixels, derivatives: with_helpers }) {
                *error.borrow_mut() = Some(e);
                break;
            }
            for l in 0..4 {
                if pixels & !quad.discarded & (1 << l) != 0 {
                    let fr = pending.fragment(lanes[l]);
                    let (x, y) = (x0 + (l as i32 & 1), y0 + (l as i32 >> 1));
                    output(&quad.outputs[l], quad.depth[l].unwrap_or(fr.z), x, y, fr.front, targets, depth);
                }
            }
        }
        pending.clear();
    };


    for (n, (primitive, id)) in primitives.iter().enumerate() {
        let id = *id;
        if let Some(boxes) = boxes {
            match boxes.get(n) {
                Some(None) => continue,
                Some(Some((y0, y1, _))) if *y1 <= setup.clip.y0 || *y0 >= setup.clip.y1 => continue,
                _ => {}
            }
        }
        if by_quads {
            // Each fragment passes the early depth test (if any) and waits
            // for its quad; a primitive's quads all run before the next
            // primitive's.
            let mut gather = |f: &raster::Fragment, plane: Option<&Plane>, targets: &mut [Rows], depth: &mut Option<Rows>| {
                if early_depth && !test(depth, f.x, f.y, f.z, f.front, true) {
                    return;
                }
                if !pending.takes(f) {
                    run_quads(&mut pending, id, plane, targets, depth);
                }
                pending.push(f);
            };
            match primitive {
                Primitive::Triangle(t) => {
                    let corners = [&t[0], &t[1], &t[2]];
                    let plane = Plane::new(&setup.viewport, corners);
                    raster::triangle(&setup, corners, 0, &mut |f| gather(f, plane.as_ref(), targets, depth));
                    run_quads(&mut pending, id, plane.as_ref(), targets, depth);
                }
                Primitive::Line(l) => {
                    let bias = flat_bias(&setup, &[&l[0], &l[1]]);
                    raster::line(&setup, &l[0], &l[1], 0, &mut |f| gather(&raster::Fragment { z: f.z + bias, ..*f }, None, targets, depth));
                    run_quads(&mut pending, id, None, targets, depth);
                }
                Primitive::Point(p) => {
                    let bias = flat_bias(&setup, &[p]);
                    raster::point(&setup, p, 1.0, &mut |f| gather(&raster::Fragment { z: f.z + bias, ..*f }, None, targets, depth));
                    run_quads(&mut pending, id, None, targets, depth);
                }
            }
            if error.borrow().is_some() {
                break;
            }
            continue;
        }
        match primitive {
            Primitive::Triangle(t) => {
                let corners = [&t[0], &t[1], &t[2]];
                let plane = Plane::new(&setup.viewport, corners);
                raster::triangle(&setup, corners, 0, &mut |f| shade(f, id, plane.as_ref(), targets, depth));
            }
            // A line's or point's bias has no slope: the same offset for
            // all its fragments.
            Primitive::Line(l) => {
                let bias = flat_bias(&setup, &[&l[0], &l[1]]);
                raster::line(&setup, &l[0], &l[1], 0, &mut |f| shade(&raster::Fragment { z: f.z + bias, ..*f }, id, None, targets, depth))
            }
            Primitive::Point(p) => {
                let bias = flat_bias(&setup, &[p]);
                raster::point(&setup, p, 1.0, &mut |f| shade(&raster::Fragment { z: f.z + bias, ..*f }, id, None, targets, depth))
            }
        }
        if error.borrow().is_some() {
            break;
        }
    }
    // What this band worked in, for the next.
    if ps_invocation.is_some() {
        scratch.invocation = ps_invocation;
    }
    if quad.is_some() {
        scratch.quad = quad;
    }
    scratch.quads = Some(pending);
    scratch.setup = Some(setup);
    (scratch.neighbour, scratch.helper_values, scratch.colour_outputs) = (neighbour, helper_values, colour_outputs);
    BandScratch::give_back(scratch);
    match error.into_inner() {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

pub fn draw(resources: &mut HashMap<u32, Resource>, pipeline: &Pipeline, call: DrawCall) -> Result<(), String> {
    draw_on(resources, pipeline, call, crate::platform::parallel::threads())
}

/// `draw`, its pixel stage split across at most `threads` processors.
fn draw_on(resources: &mut HashMap<u32, Resource>, pipeline: &Pipeline, call: DrawCall, threads: usize) -> Result<(), String> {
    if !super::stats::on() {
        return draw_timed(resources, pipeline, call, threads, None);
    }
    let started = std::time::Instant::now();
    let mut pixels = (0, super::stats::Pixels::None);
    let result = draw_timed(resources, pipeline, call, threads, Some((started, &mut pixels)));
    super::stats::draw(super::stats::Draw { total: started.elapsed().as_micros() as u64, before_pixels: pixels.0, pixels: pixels.1 });
    result
}

/// `draw_on`; with `timed`, when it started, and where to put how long it
/// took to come to the pixel stage and what that did (OTW_D3D_STATS).
fn draw_timed(
    resources: &mut HashMap<u32, Resource>,
    pipeline: &Pipeline,
    call: DrawCall,
    threads: usize,
    timed: Option<(std::time::Instant, &mut (u64, super::stats::Pixels))>,
) -> Result<(), String> {
    let Some(vs) = pipeline.vs.shader.clone() else { return Ok(()) };
    // Tessellation: a hull and a domain shader, and a patch list drawn
    // (a patch list without them draws nothing).
    let points_per_patch = if (33..=64).contains(&pipeline.topology) { (pipeline.topology - 32) as usize } else { 0 };
    let hs = pipeline.hs.shader.clone().filter(|s| s.stage == dxbc::Stage::Hull);
    let ds = pipeline.ds.shader.clone().filter(|s| s.stage == dxbc::Stage::Domain);
    let tessellation = match (hs, ds) {
        (Some(hs), Some(ds)) if points_per_patch > 0 => Some((hs, ds)),
        _ => None,
    };
    if points_per_patch > 0 && tessellation.is_none() {
        return Ok(());
    }
    let gs = pipeline.gs.shader.clone().filter(|s| s.stage == dxbc::Stage::Geometry);
    let ps = pipeline.ps.shader.clone();
    let list = indices(resources, pipeline, call);
    let (instances, first_instance) = match call {
        DrawCall::Vertices(_, _, n, first) | DrawCall::Indexed(_, _, _, n, first) => (n, first),
    };
    let (triangles, lines, points) = primitives(pipeline.topology, &list);
    let patches: Vec<Vec<usize>> = if points_per_patch > 0 {
        (0..list.len() / points_per_patch)
            .map(|i| (i * points_per_patch..(i + 1) * points_per_patch).collect::<Vec<usize>>())
            .filter(|p| p.iter().all(|&i| list[i] != u32::MAX))
            .collect()
    } else {
        Vec::new()
    };
    let gs_primitives = gs.as_ref().filter(|_| tessellation.is_none()).map(|gs| gs_inputs(gs.input_primitive(), pipeline.topology, &list));
    let nothing = if tessellation.is_some() {
        patches.is_empty()
    } else {
        match &gs_primitives {
            Some(inputs) => inputs.is_empty(),
            None => triangles.is_empty() && lines.is_empty() && points.is_empty(),
        }
    };
    if nothing {
        return Ok(());
    }
    // Stream output's buffers, and the stream the rasterizer draws.
    let so = pipeline.stream_output.clone();
    let rasterized = so.as_ref().map_or(0, |s| s.rasterized);
    let position_of = |shader: &Shader, stream: u32| {
        let is_position = |o: &&dxbc::SignatureElement| o.system_value == 1 || is(&o.name, "SV_Position");
        shader.outputs.iter().filter(is_position).find(|o| o.stream == stream).or_else(|| shader.outputs.iter().find(is_position)).map(|o| o.register as usize)
    };
    // The stages before the rasterizer: vertex, hull and domain,
    // geometry; the rasterizer takes the last one's vertices.
    let before_gs: &Shader = tessellation.as_ref().map(|(_, ds)| ds.as_ref()).unwrap_or(&vs);
    let last: &Shader = gs.as_deref().unwrap_or(before_gs);
    let vs_position = position_of(&vs, 0);
    let ds_position = tessellation.as_ref().and_then(|(_, ds)| position_of(ds, 0));
    let gs_position = |stream: u32| gs.as_deref().and_then(|gs| position_of(gs, stream));
    let hs_links = tessellation.as_ref().map(|(hs, _)| link_gs(&vs, hs)).unwrap_or_default();
    let gs_links = gs.as_deref().map(|gs| link_gs(before_gs, gs)).unwrap_or_default();
    let (links, flat, linear) = ps.as_deref().map(|ps| link(last, ps)).unwrap_or_default();

    // The targets, taken out of the resources while they are drawn into;
    // the pixel shader's UAVs and stream output's buffers likewise.
    let mut targets: Vec<(usize, Target)> = Vec::new();
    for (i, view) in pipeline.render_targets.iter().enumerate() {
        if let Some(target) = view.as_ref().and_then(|v| Target::take(resources, v)) {
            targets.push((i, target));
        }
    }
    let mut depth = pipeline.depth_stencil.as_ref().and_then(|v| Target::take(resources, v));
    let size = targets.first().map(|t| t.1.size()).or_else(|| depth.as_ref().map(Target::size)).unwrap_or((0, 0));
    let ps_uavs = core::cell::RefCell::new(take_uavs(resources, &pipeline.ps_uavs));
    let no_uavs = core::cell::RefCell::new(Vec::new());
    let mut so_buffers: Vec<Option<Resource>> = pipeline
        .so_targets
        .iter()
        .map(|t| {
            let id = (*t)?;
            so.as_ref()?;
            Some(core::mem::replace(resources.get_mut(&id)?, Resource::new_buffer(Vec::new(), 0, 0)))
        })
        .collect();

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
        set_depth_bias(&mut setup, rs, depth.as_ref().map(|d| d.format));
        setup.flat = flat.clone();
        setup.linear = linear.clone();

        let vs_binds = Binds::new(resources, &pipeline.vs, &no_uavs);
        let hs_binds = Binds::new(resources, &pipeline.hs, &no_uavs);
        let ds_binds = Binds::new(resources, &pipeline.ds, &no_uavs);
        let gs_binds = Binds::new(resources, &pipeline.gs, &no_uavs);
        let mut primitive_id = 0u32;
        // The primitives the rasterizer takes, with their IDs.
        let mut rasterize: Vec<(Primitive, u32)> = Vec::new();

        let mut gs_invocation = gs.as_deref().map(Invocation::new);
        let mut tess_invocations = tessellation.as_ref().map(|(hs, ds)| (Invocation::new(hs), Invocation::new(ds)));
        // Made once for the draw and reused by every instance: WebRender
        // draws hundreds of instances (a quad each) a call, and these were
        // a dozen heap allocations an instance (#390). `shaded` keeps the
        // shaded vertices' memory from one instance to the next; `cache`
        // finds a vertex shaded before in this instance.
        let mut cache: HashMap<u32, usize> = HashMap::new();
        let mut shaded: Vec<Vertex> = Vec::new();
        let mut vs_invocation = Invocation::new(&vs);
        // Primitives, their IDs and streams.
        let mut assembled: Vec<(Primitive, u32, u32)> = Vec::new();
        for instance in 0..instances.max(1) {
            let instance_id = first_instance + instance;
            cache.clear();
            assembled.clear();
            let mut vertex = |position: usize| -> Result<Vertex, String> {
                let id = list[position];
                if let Some(&at) = cache.get(&id) {
                    return Ok(shaded[at].clone());
                }
                let at = cache.len();
                if at == shaded.len() {
                    shaded.push(Vertex::new([0.0; 4], Vec::new()));
                }
                shade_vertex(&vs_binds, pipeline, &vs, &mut vs_invocation, id, instance_id, vs_position, &mut shaded[at])?;
                cache.insert(id, at);
                Ok(shaded[at].clone())
            };
            match (&tessellation, &gs_primitives) {
                (Some((hs, ds)), _) => {
                    let Some((hs_inv, ds_inv)) = tess_invocations.as_mut() else { return Ok(()) };
                    for patch in &patches {
                        let points = patch.iter().map(|&p| vertex(p)).collect::<Result<Vec<Vertex>, String>>()?;
                        let (domain, joined) = tessellate_patch((&**hs, &**ds), (&hs_binds, &ds_binds), (hs_inv, ds_inv), &hs_links, &points, primitive_id, ds_position)?;
                        for indices in &joined {
                            let vertices: Vec<Vertex> = indices.iter().filter_map(|&i| domain.get(i as usize).cloned()).collect();
                            match (gs.as_deref(), gs_invocation.as_mut()) {
                                (Some(gs), Some(inv)) => geometry(gs, inv, &gs_binds, &gs_links, &vertices, primitive_id, &gs_position, &mut assembled)?,
                                _ => assembled.extend(primitive_of(&vertices).map(|p| (p, primitive_id, 0))),
                            }
                        }
                        primitive_id += 1;
                    }
                }
                (None, Some(inputs)) => {
                    let (Some(gs), Some(inv)) = (gs.as_deref(), gs_invocation.as_mut()) else { return Ok(()) };
                    for input in inputs {
                        let vertices = input.iter().map(|&p| vertex(p)).collect::<Result<Vec<Vertex>, String>>()?;
                        geometry(gs, inv, &gs_binds, &gs_links, &vertices, primitive_id, &gs_position, &mut assembled)?;
                        primitive_id += 1;
                    }
                }
                _ => {
                    for t in &triangles {
                        assembled.push((Primitive::Triangle([vertex(t[0])?, vertex(t[1])?, vertex(t[2])?]), primitive_id, 0));
                        primitive_id += 1;
                    }
                    for l in &lines {
                        assembled.push((Primitive::Line([vertex(l[0])?, vertex(l[1])?]), primitive_id, 0));
                        primitive_id += 1;
                    }
                    for &p in &points {
                        assembled.push((Primitive::Point(vertex(p)?), primitive_id, 0));
                        primitive_id += 1;
                    }
                }
            }
            if let Some(so) = so.as_deref() {
                stream_out(so, &last.outputs, &mut so_buffers, &assembled);
            }
            // The pixel stage comes after every instance's vertices (it
            // may run on several processors, `shade_pixels`).
            rasterize.extend(assembled.drain(..).filter(|(_, _, stream)| *stream == rasterized).map(|(primitive, id, _)| (primitive, id)));
        }
        let compacted = if fast::plain(&pipeline.ps) { None } else { fast::compact_inputs(&mut rasterize, &links, &setup.flat, &setup.linear) };
        if let Some((_, flat, linear)) = &compacted {
            setup.flat.clone_from(flat);
            setup.linear.clone_from(linear);
        }
        let links = compacted.as_ref().map_or(&links[..], |c| &c.0[..]);
        let stage = PixelStage { pipeline, resources: &*resources, ps: ps.as_deref(), links, setup: &setup };
        let before = timed.as_ref().map(|(started, _)| started.elapsed().as_micros() as u64);
        let pixels = shade_pixels(&stage, &rasterize, &ps_uavs, &mut targets, &mut depth, threads)?;
        if let (Some(before), Some((_, out))) = (before, timed) {
            *out = (before, pixels);
        }
        Ok(())
    })();

    for (_, target) in targets {
        target.put_back(resources);
    }
    if let Some(depth) = depth {
        depth.put_back(resources);
    }
    put_back(resources, ps_uavs.into_inner());
    for (target, buffer) in pipeline.so_targets.iter().zip(so_buffers) {
        if let (Some(id), Some(buffer)) = (target, buffer) {
            if let Some(slot) = resources.get_mut(id) {
                *slot = buffer;
            }
        }
    }
    result
}

/// Run a compute shader over `groups` thread groups (Dispatch). A
/// group's threads run one after another; at a barrier each stops and
/// the next one runs, until all of them reached it, so group-shared
/// memory and the UAVs see every write before it.
pub fn dispatch(resources: &mut HashMap<u32, Resource>, pipeline: &Pipeline, groups: [u32; 3]) -> Result<(), String> {
    let Some(cs) = pipeline.cs.shader.clone().filter(|s| s.stage == dxbc::Stage::Compute) else { return Ok(()) };
    let p = cs.program();
    let size = p.thread_group.map(|n| n.max(1));
    let threads = (size[0] * size[1] * size[2]) as usize;
    if threads > 1024 {
        return Err(format!("Dispatch: {threads} threads in a group"));
    }
    let total = u64::from(groups[0]) * u64::from(groups[1]) * u64::from(groups[2]);
    if total == 0 {
        return Ok(());
    }
    if total * threads as u64 > 1 << 26 {
        return Err(format!("Dispatch: {total} groups of {threads} threads"));
    }
    let uavs = core::cell::RefCell::new(take_uavs(resources, &pipeline.cs_uavs));
    let result = (|| -> Result<(), String> {
        let binds = Binds::new(resources, &pipeline.cs, &uavs);
        let mut invocations: Vec<Invocation> = (0..threads).map(|_| Invocation::new(&cs)).collect();
        let mut at: Vec<Option<usize>> = vec![None; threads];
        for gz in 0..groups[2] {
            for gy in 0..groups[1] {
                for gx in 0..groups[0] {
                    let mut shared: Vec<Vec<u32>> = p.shared.iter().map(|s| vec![0; s.2 as usize]).collect();
                    for (t, inv) in invocations.iter_mut().enumerate() {
                        let t32 = t as u32;
                        let local = [t32 % size[0], (t32 / size[0]) % size[1], t32 / (size[0] * size[1])];
                        let group = [gx, gy, gz];
                        inv.group = group;
                        inv.group_thread = local;
                        inv.thread = core::array::from_fn(|i| group[i] * size[i] + local[i]);
                        inv.group_index = t32;
                        at[t] = Some(0);
                    }
                    let mut fresh = true;
                    loop {
                        let mut waiting = false;
                        for (t, inv) in invocations.iter_mut().enumerate() {
                            let Some(pc) = at[t] else { continue };
                            match dxbc::resume(&cs, inv, &binds, pc, fresh, &mut shared)? {
                                dxbc::Run::Done => at[t] = None,
                                dxbc::Run::Barrier(next) => {
                                    at[t] = Some(next);
                                    waiting = true;
                                }
                            }
                        }
                        fresh = false;
                        if !waiting {
                            break;
                        }
                    }
                }
            }
        }
        Ok(())
    })();
    put_back(resources, uavs.into_inner());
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
    let clear = |chunk: &mut [u8]| {
        if flags & 1 != 0 {
            format::write_depth(format, depth, chunk);
        }
        if flags & 2 != 0 {
            format::write_stencil(format, stencil, chunk);
        }
    };
    let fill = depth_stencil_fill(size, &clear);
    for slice in view.first_slice..(view.first_slice + slices).min(texture.array) {
        let index = texture.subresource(mip, slice);
        if let Some(data) = texture.data.get_mut(index) {
            match &fill {
                Some(fill) => fill.apply(data),
                None => data.chunks_exact_mut(size).for_each(clear),
            }
        }
    }
}

/// What clearing one texel does, found once for a whole clear: each byte
/// is set to a value or kept (a depth-only clear of D24S8 keeps the
/// stencil byte). None when a byte depends on the texel otherwise.
pub(crate) struct TexelFill {
    template: Vec<u8>,
    /// Which bytes the clear writes; all of them for a plain copy.
    written: Vec<bool>,
}

impl TexelFill {
    /// Clear every texel of `data` as the per-texel clear would.
    pub(crate) fn apply(&self, data: &mut [u8]) {
        let size = self.template.len();
        if self.written.iter().all(|w| *w) {
            for chunk in data.chunks_exact_mut(size) {
                chunk.copy_from_slice(&self.template);
            }
            return;
        }
        let bytes: Vec<usize> = (0..size).filter(|&i| self.written[i]).collect();
        for chunk in data.chunks_exact_mut(size) {
            for &i in &bytes {
                chunk[i] = self.template[i];
            }
        }
    }
}

/// The clear of one texel run on two texels of all-0 and all-1 bits: the
/// bytes both end the same are written, those that keep their bits kept.
pub(crate) fn depth_stencil_fill(size: usize, clear: &dyn Fn(&mut [u8])) -> Option<TexelFill> {
    if size == 0 {
        return None;
    }
    let (mut low, mut high) = (vec![0u8; size], vec![0xFFu8; size]);
    clear(&mut low);
    clear(&mut high);
    let mut written = Vec::with_capacity(size);
    for i in 0..size {
        if low[i] == high[i] {
            written.push(true);
        } else if low[i] == 0 && high[i] == 0xFF {
            written.push(false);
        } else {
            return None;
        }
    }
    Some(TexelFill { template: low, written })
}

/// ClearUnorderedAccessViewUint (`values` as integers) and ...Float (as
/// floats' bits): every element of the view; a raw or structured
/// buffer's dwords take the first value.
pub fn clear_uav(resources: &mut HashMap<u32, Resource>, view: &View, values: [u32; 4], float: bool) {
    let Some(resource) = resources.get_mut(&view.resource) else { return };
    let stride = resource.stride;
    let element = |format: u32| -> Vec<u8> {
        let mut texel = vec![0u8; format::size(format).unwrap_or(4) as usize];
        if float {
            format::write_f32(format, values.map(f32::from_bits), &mut texel);
        } else {
            format::write_raw(format, values, &mut texel);
        }
        texel
    };
    match &mut resource.data {
        Data::Buffer(bytes) => {
            let structured = view.flags & 1 != 0 || stride != 0 || format::size(view.format).is_none();
            let size = if structured { 4 } else { format::size(view.format).unwrap_or(4) as usize };
            let base = if structured { view.first_element as usize * if stride != 0 && view.flags & 1 == 0 { stride as usize } else { 4 } } else { view.first_element as usize * size };
            let length = if view.elements == 0 {
                bytes.len().saturating_sub(base)
            } else if structured {
                view.elements as usize * if stride != 0 && view.flags & 1 == 0 { stride as usize } else { 4 }
            } else {
                view.elements as usize * size
            };
            let texel = if structured { values[0].to_le_bytes().to_vec() } else { element(view.format) };
            let end = (base + length).min(bytes.len());
            if let Some(range) = bytes.get_mut(base..end) {
                for chunk in range.chunks_exact_mut(texel.len()) {
                    chunk.copy_from_slice(&texel);
                }
            }
        }
        Data::Texture(texture) => {
            if texture.is_compressed() {
                return;
            }
            let texel = element(view.format_of(texture));
            let mip = view.first_mip.min(texture.mips.max(1) - 1);
            let slices = if view.dimension == 8 { 1 } else { view.slices.max(1) };
            for slice in view.first_slice..(view.first_slice + slices).min(texture.array) {
                let index = texture.subresource(mip, slice);
                if let Some(data) = texture.data.get_mut(index) {
                    for chunk in data.chunks_exact_mut(texel.len()) {
                        chunk.copy_from_slice(&texel);
                    }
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

/// A texture's first subresource as ARGB pixels, alpha kept (a
/// DirectComposition visual blends a premultiplied swap chain, #206).
pub fn picture_argb(texture: &Texture) -> Vec<u32> {
    let size = texture.element_size();
    let Some(data) = texture.data.first() else { return Vec::new() };
    let count = (texture.width * texture.height) as usize;
    // B8G8R8A8 (UNORM, SRGB): each texel is the ARGB word already.
    if matches!(texture.format, format::B8G8R8A8_UNORM | format::B8G8R8A8_UNORM_SRGB) && size == 4 {
        return data.chunks_exact(4).take(count).map(|t| u32::from_le_bytes([t[0], t[1], t[2], t[3]])).collect();
    }
    data.chunks_exact(size).take(count).map(|texel| raster::pack_argb(format::read_f32(texture.format, texel))).collect()
}

mod fast;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod webrender;
