//! An OpenGL 1.1 rendering context: the fixed-function state machine and
//! its framebuffer, drawn by the software rasterizer (`win32::raster`).
//!
//! Calls arrive as [`Cmd`]s, already read from the program's memory by the
//! API layer (`opengl::api`), so a display list is simply the commands it
//! recorded, and the context can be tested without a program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::{
    fixed::{Combine, Fog, Stencil, TexGen, TexUnit},
    objects::{Objects, VertexArray, MAX_ATTRIBS},
    shading::FragmentProgram,
};
use crate::win32::raster::{
    self,
    BlendOp, Compare, Convention, Cull, Factor, Setup, Vertex, Viewport,
};

pub const GL_NO_ERROR: u32 = 0;
pub const GL_INVALID_ENUM: u32 = 0x0500;
pub const GL_INVALID_VALUE: u32 = 0x0501;
pub const GL_INVALID_OPERATION: u32 = 0x0502;
pub const GL_STACK_OVERFLOW: u32 = 0x0503;
pub const GL_STACK_UNDERFLOW: u32 = 0x0504;
pub const GL_OUT_OF_MEMORY: u32 = 0x0505;

// Primitives.
pub const GL_POINTS: u32 = 0;
pub const GL_LINES: u32 = 1;
pub const GL_LINE_LOOP: u32 = 2;
pub const GL_LINE_STRIP: u32 = 3;
pub const GL_TRIANGLES: u32 = 4;
pub const GL_TRIANGLE_STRIP: u32 = 5;
pub const GL_TRIANGLE_FAN: u32 = 6;
pub const GL_QUADS: u32 = 7;
pub const GL_QUAD_STRIP: u32 = 8;
pub const GL_POLYGON: u32 = 9;

// Capabilities.
pub const GL_CULL_FACE: u32 = 0x0B44;
pub const GL_LIGHTING: u32 = 0x0B50;
pub const GL_COLOR_MATERIAL: u32 = 0x0B57;
pub const GL_FOG: u32 = 0x0B60;
pub const GL_DEPTH_TEST: u32 = 0x0B71;
pub const GL_ALPHA_TEST: u32 = 0x0BC0;
pub const GL_BLEND: u32 = 0x0BE2;
pub const GL_SCISSOR_TEST: u32 = 0x0C11;
pub const GL_TEXTURE_2D: u32 = 0x0DE1;
pub const GL_NORMALIZE: u32 = 0x0BA1;
pub const GL_LIGHT0: u32 = 0x4000;

pub const GL_MODELVIEW: u32 = 0x1700;
pub const GL_PROJECTION: u32 = 0x1701;
pub const GL_TEXTURE: u32 = 0x1702;

pub const GL_COLOR_BUFFER_BIT: u32 = 0x4000;
pub const GL_DEPTH_BUFFER_BIT: u32 = 0x0100;
pub const GL_STENCIL_BUFFER_BIT: u32 = 0x0400;
pub const GL_ACCUM_BUFFER_BIT: u32 = 0x0200;

pub const GL_FRONT: u32 = 0x0404;
pub const GL_BACK: u32 = 0x0405;
pub const GL_FRONT_AND_BACK: u32 = 0x0408;
pub const GL_CW: u32 = 0x0900;
pub const GL_CCW: u32 = 0x0901;
pub const GL_FLAT: u32 = 0x1D00;
pub const GL_POINT: u32 = 0x1B00;
pub const GL_LINE: u32 = 0x1B01;
pub const GL_FILL: u32 = 0x1B02;
pub const GL_MULTISAMPLE: u32 = 0x809D;
pub const GL_SAMPLE_ALPHA_TO_COVERAGE: u32 = 0x809E;
pub const GL_SAMPLE_ALPHA_TO_ONE: u32 = 0x809F;
pub const GL_SAMPLE_COVERAGE: u32 = 0x80A0;
pub const GL_SAMPLE_MASK: u32 = 0x8E51;

/// The first `n` samples, as a mask.
pub fn samples_mask(n: u32) -> u32 {
    if n >= 32 {
        u32::MAX
    } else {
        (1u32 << n) - 1
    }
}

pub const GL_NEAREST: u32 = 0x2600;
pub const GL_LINEAR: u32 = 0x2601;
pub const GL_TEXTURE_MAG_FILTER: u32 = 0x2800;
pub const GL_TEXTURE_MIN_FILTER: u32 = 0x2801;
pub const GL_TEXTURE_WRAP_S: u32 = 0x2802;
pub const GL_TEXTURE_WRAP_T: u32 = 0x2803;
pub const GL_TEXTURE_BORDER_COLOR: u32 = 0x1004;
pub const GL_TEXTURE_ENV_MODE: u32 = 0x2200;
pub const GL_TEXTURE_ENV_COLOR: u32 = 0x2201;
pub const GL_MODULATE: u32 = 0x2100;
pub const GL_DECAL: u32 = 0x2101;
pub const GL_REPLACE: u32 = 0x1E01;
pub const GL_ADD: u32 = 0x0104;
pub const GL_BLEND_ENV: u32 = 0x0BE2;

// Lights and materials.
pub const GL_AMBIENT: u32 = 0x1200;
pub const GL_DIFFUSE: u32 = 0x1201;
pub const GL_SPECULAR: u32 = 0x1202;
pub const GL_POSITION: u32 = 0x1203;
pub const GL_SPOT_DIRECTION: u32 = 0x1204;
pub const GL_SPOT_EXPONENT: u32 = 0x1205;
pub const GL_SPOT_CUTOFF: u32 = 0x1206;
pub const GL_CONSTANT_ATTENUATION: u32 = 0x1207;
pub const GL_LINEAR_ATTENUATION: u32 = 0x1208;
pub const GL_QUADRATIC_ATTENUATION: u32 = 0x1209;
pub const GL_EMISSION: u32 = 0x1600;
pub const GL_SHININESS: u32 = 0x1601;
pub const GL_AMBIENT_AND_DIFFUSE: u32 = 0x1602;
pub const GL_COLOR_INDEXES: u32 = 0x1603;
pub const GL_LIGHT_MODEL_AMBIENT: u32 = 0x0B53;
pub const GL_LIGHT_MODEL_TWO_SIDE: u32 = 0x0B52;
pub const GL_VERTEX_PROGRAM_POINT_SIZE: u32 = 0x8642;
pub const GL_VERTEX_PROGRAM_TWO_SIDE: u32 = 0x8643;

/// A vertex as the program gave it: object position and the current
/// colour, texture coordinates and normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlVertex {
    pub position: [f32; 4],
    pub color: [f32; 4],
    pub texcoord: [f32; 4],
    pub normal: [f32; 3],
    /// Texture units 1-7's coordinates (glMultiTexCoord).
    pub multi: [[f32; 4]; 7],
    /// glFogCoord's coordinate.
    pub fog: f32,
    /// glEdgeFlag's flag: whether the polygon edge from this vertex is
    /// a boundary one (drawn in GL_LINE, its vertex in GL_POINT).
    pub edge: bool,
}

/// Texture coordinates nobody gave: (0, 0, 0, 1).
pub const NO_TEXCOORD: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// A state change or drawing command (what display lists record).
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Enable(u32, bool),
    ClearColor([f32; 4]),
    ClearDepth(f32),
    ClearStencil(u32),
    Clear(u32),
    Viewport([i32; 4]),
    Scissor([i32; 4]),
    DepthRange(f32, f32),
    MatrixMode(u32),
    LoadIdentity,
    LoadMatrix([f32; 16]),
    MultMatrix([f32; 16]),
    PushMatrix,
    PopMatrix,
    Begin(u32),
    End,
    Vertex([f32; 4]),
    Color([f32; 4]),
    TexCoord([f32; 4]),
    Normal([f32; 3]),
    DepthFunc(u32),
    DepthMask(bool),
    ColorMask([bool; 4]),
    BlendFunc(u32, u32, u32, u32),
    BlendEquation(u32),
    BlendColor([f32; 4]),
    CullFace(u32),
    FrontFace(u32),
    ShadeModel(u32),
    AlphaFunc(u32, f32),
    PolygonMode(u32, u32),
    PointSize(f32),
    LineWidth(f32),
    BindTexture(u32),
    TexParameter(u32, [f32; 4]),
    TexEnv(u32, [f32; 4]),
    /// Level, width, height, texels as 0xAARRGGBB rows from the bottom.
    TexImage(u32, u32, u32, Vec<u32>),
    TexSubImage(u32, i32, i32, u32, u32, Vec<u32>),
    Light(u32, u32, [f32; 4]),
    Material(u32, u32, [f32; 4]),
    LightModel(u32, [f32; 4]),
    ColorMaterial(u32, u32),
    CallList(u32),
    /// glActiveTexture: the unit later texture calls are for.
    ActiveTexture(u32),
    /// glPolygonOffset: factor, units.
    PolygonOffset(f32, f32),
    /// glVertexAttrib*: a generic attribute's current value (raw bits).
    VertexAttrib(u32, [u32; 4]),
    /// glRasterPos (object coordinates), glWindowPos (window ones).
    RasterPos([f32; 4]),
    WindowPos([f32; 3]),
    /// glDrawPixels: width, height, texels (0xAARRGGBB, bottom row first).
    DrawPixels(u32, u32, Vec<u32>),
    /// glBitmap.
    Bitmap(super::pixels::Bitmap),
    /// Vertex arrays, already read: mode and vertices.
    Draw(u32, Vec<GlVertex>),
    /// glMultiTexCoord: a unit's current coordinates.
    MultiTexCoord(u32, [f32; 4]),
    /// glFog*: name and value.
    Fog(u32, [f32; 4]),
    /// glFogCoord.
    FogCoord(f32),
    /// glTexGen*: coordinate (GL_S..GL_Q), name, value.
    TexGen(u32, u32, [f32; 4]),
    /// glStencilFuncSeparate: face, function, reference, mask.
    StencilFunc(u32, u32, i32, u32),
    /// glStencilOpSeparate: face, stencil fail, depth fail, depth pass.
    StencilOp(u32, u32, u32, u32),
    /// glStencilMaskSeparate: face, mask.
    StencilMask(u32, u32),
    /// glAccum: operation, value.
    Accum(u32, f32),
    ClearAccum([f32; 4]),
    /// glLineStipple: factor, pattern.
    LineStipple(u32, u16),
    /// glPolygonStipple: 32 rows from the bottom, the leftmost pixel the
    /// most significant bit.
    PolygonStipple(Vec<u32>),
    /// glMap1 / glMap2: a map's target and the map, or the error its
    /// arguments are.
    Map(u32, Result<super::fixed::EvalMap, u32>),
    /// glEvalCoord1 (v None) / glEvalCoord2: u, v.
    EvalCoord(f32, Option<f32>),
    /// glEvalPoint1 (j None) / glEvalPoint2: i, j.
    EvalPoint(i32, Option<i32>),
    /// glMapGrid1 (v None) / glMapGrid2: each (segments, first, last).
    MapGrid((i32, f32, f32), Option<(i32, f32, f32)>),
    /// glEvalMesh1: mode, i1, i2.
    EvalMesh1(u32, i32, i32),
    /// glEvalMesh2: mode, (i1, i2), (j1, j2).
    EvalMesh2(u32, (i32, i32), (i32, i32)),
    LogicOp(u32),
    PixelZoom(f32, f32),
    PixelTransfer(u32, f32),
    /// glCopyPixels: x, y, width, height, type.
    CopyPixels(i32, i32, u32, u32, u32),
    /// glBindTexture of a target other than GL_TEXTURE_2D.
    BindTextureTo(u32, u32),
    /// glTexParameter of a target other than GL_TEXTURE_2D.
    TexParameterOf(u32, u32, [f32; 4]),
    /// A texture upload of any target or format (`textures`).
    TexUpload(Box<super::textures::TexUpload>),
    /// glTexImage's target, level, internal format and border: what
    /// glGetTexLevelParameter reads back of the level.
    TexLevelFormat(u32, u32, u32, u32),
    /// The error a call's arguments are, raised where the call runs (at
    /// once, or each time the display list it was compiled into does).
    Error(u32),
    /// glDrawBuffers / glDrawBuffer.
    DrawBuffers(Vec<u32>),
    /// glReadBuffer.
    ReadBuffer(u32),
    /// The name stack (selection mode's): glInitNames, glPushName,
    /// glPopName, glLoadName.
    InitNames,
    PushName(u32),
    PopName,
    LoadName(u32),
    /// glPassThrough (feedback mode's).
    PassThrough(f32),
    /// glEdgeFlag.
    EdgeFlag(bool),
    /// glClipPlane: the plane and its equation in object coordinates.
    ClipPlane(u32, [f64; 4]),
    /// glPixelMap: the map and its values (as glPixelMapfv's).
    PixelMap(u32, Vec<f32>),
    /// glDrawPixels of GL_STENCIL_INDEX (true) or GL_COLOR_INDEX: width,
    /// height, the indices bottom row first.
    DrawIndices(bool, u32, u32, Vec<i64>),
    /// glDrawPixels of GL_DEPTH_COMPONENT (no stencil) or GL_DEPTH_STENCIL:
    /// width, height, the depths (before GL_DEPTH_SCALE and GL_DEPTH_BIAS)
    /// and the stencil indices, bottom row first.
    DrawDepth(u32, u32, Vec<f32>, Option<Vec<i64>>),
    /// glPushAttrib / glPopAttrib (compiled into display lists, #252).
    PushAttrib(u32),
    PopAttrib,
    /// glListBase, and glCallLists' names: the base is added when the
    /// lists are called, not when a list holding the call is compiled.
    ListBase(u32),
    CallLists(Vec<u32>),
    /// glRasterPos / glDrawPixels are left out; anything else accepted
    /// without effect.
    Nop,
}

#[derive(Clone, Debug)]
pub struct Texture {
    pub width: u32,
    pub height: u32,
    /// 0xAARRGGBB, bottom row first (OpenGL's order).
    pub texels: Vec<u32>,
    pub min_filter: u32,
    pub mag_filter: u32,
    pub wrap_s: u32,
    pub wrap_t: u32,
    pub border: [f32; 4],
    /// The internal format glTexImage gave.
    pub internal: u32,
    /// Mip levels from 1: width, height, texels.
    pub levels: Vec<(u32, u32, Vec<u32>)>,
    /// A depth texture's values (bottom row first): what it samples.
    pub depth: Option<Vec<f32>>,
    /// GL_TEXTURE_COMPARE_FUNC (shadow samplers).
    pub compare_func: u32,
    /// The target it was first bound to (0: GL_TEXTURE_2D).
    pub target: u32,
    /// Layers of level 0: a 3D texture's depth, an array's layers, a
    /// cube map's six faces (0 or 1: one).
    pub layers: u32,
    /// Float and integer formats: level 0's texels unclamped (integers as
    /// their bits), and each mip level's (`textures`).
    pub floats: Option<Vec<[f32; 4]>>,
    pub float_levels: Vec<Option<Vec<[f32; 4]>>>,
    pub wrap_r: u32,
    /// GL_TEXTURE_COMPARE_MODE.
    pub compare_mode: u32,
    /// GL_TEXTURE_MIN_LOD, GL_TEXTURE_MAX_LOD, GL_TEXTURE_LOD_BIAS.
    pub lod: [f32; 3],
    /// GL_TEXTURE_MAX_LEVEL, and GL_TEXTURE_BASE_LEVEL (kept for
    /// glGetTexParameter: drawing starts at level 0).
    pub max_level: u32,
    pub base_level: u32,
    /// GL_TEXTURE_PRIORITY (kept for glGetTexParameter).
    pub priority: f32,
    /// GL_GENERATE_MIPMAP: levels made again with each upload.
    pub auto_mipmap: bool,
    /// The sampler object bound to its unit, for the draw (glBindSampler).
    pub sampler_object: Option<super::textures::SamplerParams>,
    /// A multisample texture's samples (0: not one) and whether their
    /// locations are fixed. `texels` are its sample 0, and
    /// `sample_texels` samples 1 on, each as many texels as `texels`
    /// (same order): what the rasterizer covers sample by sample at the
    /// standard positions, and a resolve averages.
    pub samples: u32,
    pub fixed_samples: bool,
    pub sample_texels: Vec<u32>,
    /// A float multisample texture's samples 1 on as floats (as
    /// `sample_texels`), and a depth one's depths (bottom row first).
    pub sample_floats: Option<Vec<[f32; 4]>>,
    pub sample_depth: Vec<f32>,
    /// Each level's internal format and border as glTexImage gave them
    /// (by level; None: not given, a level made some other way).
    pub level_formats: Vec<Option<(u32, u32)>>,
    /// Each level's border, by level (None: none), with the whole image
    /// it was given (`borders`).
    pub level_borders: Vec<Option<super::borders::Border>>,
    /// A depth-stencil texture's stencil indices by level (None: none
    /// given), one a texel in `texels`' order: what GL_DEPTH_STENCIL
    /// data gave it and glGetTexImage reads back (#320).
    pub stencil_levels: Vec<Option<Vec<u8>>>,
    /// The blocks glCompressedTexImage gave its levels' layers, for
    /// glGetCompressedTexImage to give back (`compress`, #328).
    pub compressed_blocks: Vec<super::compress::KeptBlocks>,
}

impl Default for Texture {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            texels: Vec::new(),
            min_filter: 0x2702, // GL_NEAREST_MIPMAP_LINEAR
            mag_filter: GL_LINEAR,
            wrap_s: 0x2901, // GL_REPEAT
            wrap_t: 0x2901,
            border: [0.0; 4],
            internal: 0x1908,
            levels: Vec::new(),
            depth: None,
            compare_func: 0x0203, // GL_LEQUAL
            target: 0,
            layers: 1,
            floats: None,
            float_levels: Vec::new(),
            wrap_r: 0x2901,
            compare_mode: 0,
            lod: [-1000.0, 1000.0, 0.0],
            max_level: 1000,
            base_level: 0,
            priority: 1.0,
            auto_mipmap: false,
            sampler_object: None,
            samples: 0,
            fixed_samples: true,
            sample_texels: Vec::new(),
            sample_floats: None,
            sample_depth: Vec::new(),
            level_formats: Vec::new(),
            level_borders: Vec::new(),
            stencil_levels: Vec::new(),
            compressed_blocks: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Light {
    pub enabled: bool,
    pub ambient: [f32; 4],
    pub diffuse: [f32; 4],
    pub specular: [f32; 4],
    /// In eye coordinates (transformed by the modelview when set).
    pub position: [f32; 4],
    pub attenuation: [f32; 3],
    /// GL_SPOT_DIRECTION in eye coordinates (the modelview's upper 3x3
    /// when set), GL_SPOT_EXPONENT and GL_SPOT_CUTOFF (180: no spot).
    pub spot_direction: [f32; 3],
    pub spot_exponent: f32,
    pub spot_cutoff: f32,
}

impl Light {
    /// The spotlight factor of a vertex `to_light` (unit vector) from
    /// it: 1 without a spot (cutoff 180), 0 outside its cone, else the
    /// cosine to its direction raised to its exponent.
    pub fn spot(&self, to_light: [f32; 3]) -> f32 {
        if self.spot_cutoff == 180.0 {
            return 1.0;
        }
        let from_light = to_light.map(|v| -v);
        let cos = dot3(from_light, normalize3(self.spot_direction));
        if cos < self.spot_cutoff.to_radians().cos() {
            0.0
        } else {
            cos.max(0.0).powf(self.spot_exponent)
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Material {
    pub ambient: [f32; 4],
    pub diffuse: [f32; 4],
    pub specular: [f32; 4],
    pub emission: [f32; 4],
    pub shininess: f32,
    /// GL_COLOR_INDEXES: kept for glGetMaterial (no colour-index mode).
    pub color_indexes: [f32; 3],
}

impl Default for Material {
    fn default() -> Self {
        Self {
            ambient: [0.2, 0.2, 0.2, 1.0],
            diffuse: [0.8, 0.8, 0.8, 1.0],
            specular: [0.0, 0.0, 0.0, 1.0],
            emission: [0.0, 0.0, 0.0, 1.0],
            shininess: 0.0,
            color_indexes: [0.0, 1.0, 1.0],
        }
    }
}

pub type Matrix = [f32; 16];

pub const IDENTITY: Matrix = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// `a * b`, column-major (OpenGL's order).
pub fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    let mut out = [0.0; 16];
    for column in 0..4 {
        for row in 0..4 {
            out[column * 4 + row] = (0..4).map(|k| a[k * 4 + row] * b[column * 4 + k]).sum();
        }
    }
    out
}

/// `vertex` with its values drawn flat (`flat`) taken from `provoking`.
fn with_flat_values(vertex: &Vertex, provoking: &Vertex, flat: &[bool]) -> Vertex {
    let values = vertex
        .values
        .iter()
        .enumerate()
        .map(|(i, &v)| if flat.get(i).copied().unwrap_or(false) { provoking.values.get(i).copied().unwrap_or(v) } else { v })
        .collect();
    Vertex::new(vertex.position, values)
}

pub fn transform(m: &Matrix, v: [f32; 4]) -> [f32; 4] {
    let mut out = [0.0; 4];
    for (row, slot) in out.iter_mut().enumerate() {
        *slot = m[row] * v[0] + m[4 + row] * v[1] + m[8 + row] * v[2] + m[12 + row] * v[3];
    }
    out
}

/// The inverse of the upper 3x3 part, transposed (for normals).
pub(super) fn normal_matrix(m: &Matrix) -> [[f32; 3]; 3] {
    let a = |r: usize, c: usize| m[c * 4 + r];
    let det = a(0, 0) * (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0))
        + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0));
    let d = if det.abs() > 1e-12 { 1.0 / det } else { 1.0 };
    // Cofactor matrix / det = inverse transposed.
    [
        [
            (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) * d,
            -(a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0)) * d,
            (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0)) * d,
        ],
        [
            -(a(0, 1) * a(2, 2) - a(0, 2) * a(2, 1)) * d,
            (a(0, 0) * a(2, 2) - a(0, 2) * a(2, 0)) * d,
            -(a(0, 0) * a(2, 1) - a(0, 1) * a(2, 0)) * d,
        ],
        [
            (a(0, 1) * a(1, 2) - a(0, 2) * a(1, 1)) * d,
            -(a(0, 0) * a(1, 2) - a(0, 2) * a(1, 0)) * d,
            (a(0, 0) * a(1, 1) - a(0, 1) * a(1, 0)) * d,
        ],
    ]
}

pub(super) fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if length > 0.0 {
        [v[0] / length, v[1] / length, v[2] / length]
    } else {
        v
    }
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// glFrustum's matrix.
pub fn frustum(l: f64, r: f64, b: f64, t: f64, n: f64, f: f64) -> Matrix {
    let mut m = [0.0f32; 16];
    m[0] = (2.0 * n / (r - l)) as f32;
    m[5] = (2.0 * n / (t - b)) as f32;
    m[8] = ((r + l) / (r - l)) as f32;
    m[9] = ((t + b) / (t - b)) as f32;
    m[10] = (-(f + n) / (f - n)) as f32;
    m[11] = -1.0;
    m[14] = (-2.0 * f * n / (f - n)) as f32;
    m
}

/// glOrtho's matrix.
pub fn ortho(l: f64, r: f64, b: f64, t: f64, n: f64, f: f64) -> Matrix {
    let mut m = IDENTITY;
    m[0] = (2.0 / (r - l)) as f32;
    m[5] = (2.0 / (t - b)) as f32;
    m[10] = (-2.0 / (f - n)) as f32;
    m[12] = (-(r + l) / (r - l)) as f32;
    m[13] = (-(t + b) / (t - b)) as f32;
    m[14] = (-(f + n) / (f - n)) as f32;
    m
}

/// glRotate's matrix: `angle` degrees about (x, y, z).
pub fn rotate(angle: f32, x: f32, y: f32, z: f32) -> Matrix {
    let [x, y, z] = normalize3([x, y, z]);
    let (s, c) = (angle.to_radians().sin(), angle.to_radians().cos());
    let k = 1.0 - c;
    [
        x * x * k + c,
        y * x * k + z * s,
        x * z * k - y * s,
        0.0,
        x * y * k - z * s,
        y * y * k + c,
        y * z * k + x * s,
        0.0,
        x * z * k + y * s,
        y * z * k - x * s,
        z * z * k + c,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
    ]
}

pub fn translate(x: f32, y: f32, z: f32) -> Matrix {
    let mut m = IDENTITY;
    m[12] = x;
    m[13] = y;
    m[14] = z;
    m
}

pub fn scale(x: f32, y: f32, z: f32) -> Matrix {
    let mut m = IDENTITY;
    m[0] = x;
    m[5] = y;
    m[10] = z;
    m
}

/// A context's state and its framebuffer.
#[derive(Clone, Debug)]
pub struct Context {
    pub width: u32,
    pub height: u32,
    /// 0xAARRGGBB, top row first.
    pub color: Vec<u32>,
    pub depth: Vec<f32>,
    pub error: u32,
    pub clear_color: [f32; 4],
    pub clear_depth: f32,
    pub clear_stencil: u32,
    /// x, y (from the bottom), width, height.
    pub viewport: [i32; 4],
    pub viewport_set: bool,
    pub scissor: [i32; 4],
    pub depth_range: (f32, f32),
    pub matrix_mode: u32,
    pub modelview: Vec<Matrix>,
    pub projection: Vec<Matrix>,
    pub texture_matrix: Vec<Matrix>,
    pub enabled: HashMap<u32, bool>,
    pub depth_func: Compare,
    pub depth_mask: bool,
    pub blend: raster::Blend,
    pub blend_color: [f32; 4],
    pub cull_mode: u32,
    pub front_face: u32,
    pub shade_flat: bool,
    pub alpha_func: Compare,
    pub alpha_ref: f32,
    pub polygon_mode: [u32; 2],
    pub point_size: f32,
    pub current: GlVertex,
    pub primitive: Option<u32>,
    pub pending: Vec<GlVertex>,
    pub textures: HashMap<u32, Texture>,
    /// The proxy targets' level state, by (proxy target, level).
    pub proxies: HashMap<(u32, u32), super::proxy::ProxyLevel>,
    pub bound_texture: u32,
    pub tex_env_mode: u32,
    pub tex_env_color: [f32; 4],
    pub lights: [Light; 8],
    pub material: Material,
    /// The back faces' material, and GL_LIGHT_MODEL_TWO_SIDE: back
    /// faces lit by it, their normals turned around.
    pub back_material: Material,
    pub light_two_side: bool,
    pub light_model_ambient: [f32; 4],
    pub color_material: (u32, u32),
    pub lists: HashMap<u32, Vec<Cmd>>,
    /// The display list being recorded, and whether its commands run too.
    pub recording: Option<(u32, Vec<Cmd>, bool)>,
    /// Nesting of glCallList.
    depth_of_calls: u32,
    /// Buffers, programs, vertex arrays, framebuffers... (OpenGL 1.5-3.3).
    pub objects: Objects,
    /// GL_ARRAY_BUFFER's binding.
    pub array_buffer: u32,
    /// Other buffer targets' bindings (copy, pixel pack/unpack...).
    pub other_buffers: HashMap<u32, u32>,
    pub vertex_array: u32,
    /// Vertex array object 0's state.
    pub default_vao: VertexArray,
    /// glUseProgram's.
    pub program: u32,
    pub draw_framebuffer: u32,
    pub read_framebuffer: u32,
    pub renderbuffer: u32,
    /// The window's framebuffer while an object is bound: width, height,
    /// colour, depth.
    pub window_framebuffer: Option<(u32, u32, Vec<u32>, Vec<f32>)>,
    /// GL_UNIFORM_BUFFER binding points: buffer, offset, size.
    pub uniform_buffers: Vec<(u32, u32, u32)>,
    /// glActiveTexture's unit, and each unit's GL_TEXTURE_2D binding (the
    /// active one's is `bound_texture`).
    pub active_texture: u32,
    pub units: [u32; 16],
    /// Generic attributes' current values (glVertexAttrib), raw bits.
    pub generic: [[u32; 4]; MAX_ATTRIBS],
    /// The version a context reports, and whether it is a core profile.
    pub version: (u32, u32),
    pub core: bool,
    pub polygon_offset: (f32, f32),
    /// Every program through the interpreter (no affine path): tests
    /// compare the two.
    pub interpret: bool,
    pub line_width: f32,
    /// The raster position (window x, y, z) and colour; None: invalid.
    pub raster_pos: Option<([f32; 3], [f32; 4])>,
    /// Each texture unit's fixed-function state; the active unit's is
    /// the fields above (`tex_env_mode`, `tex_env_color`,
    /// `texture_matrix`, its `fixed::UNIT_CAPS` in `enabled`) and
    /// `combine`, `texgen` and `lod_bias`.
    pub tex_units: Vec<TexUnit>,
    pub combine: Combine,
    pub texgen: [TexGen; 4],
    pub lod_bias: f32,
    /// Each unit's bindings of targets other than GL_TEXTURE_2D:
    /// (unit, target) to texture.
    pub bindings: HashMap<(u32, u32), u32>,
    pub fog: Fog,
    /// The stencil buffer (top row first, as `color`), and whether the
    /// framebuffer drawn into has one.
    pub stencil: Vec<u8>,
    pub has_stencil: bool,
    pub stencil_state: Stencil,
    /// The window's stencil buffer while a framebuffer object is bound.
    pub window_stencil: Option<Vec<u8>>,
    /// The accumulation buffer (the window's; top row first) and
    /// glClearAccum's value.
    pub accum: Vec<[f32; 4]>,
    pub clear_accum: [f32; 4],
    pub line_stipple: (u32, u16),
    pub polygon_stipple: Vec<u32>,
    /// The evaluator maps glMap set, by target (`fixed::EvalMap`): kept
    /// for glGetMap (no evaluation).
    pub maps: HashMap<u32, super::fixed::EvalMap>,
    pub logic_op: u32,
    pub pixel_zoom: (f32, f32),
    /// glPixelTransfer: red, green, blue, alpha scale and bias.
    pub pixel_scale: [f32; 4],
    pub pixel_bias: [f32; 4],
    /// glPixelTransfer's maps, index shift and offset, and glPixelMap.
    pub pixel_maps: super::pixels::PixelMaps,
    /// The window's draw and read buffers (GL_BACK...).
    pub window_draw_buffers: Vec<u32>,
    pub window_read_buffer: u32,
    /// A framebuffer object's colour attachments past 0 while it is
    /// bound (`framebuffer`).
    pub extra_color: Vec<super::framebuffer::ExtraBuffer>,
    /// Attachment 0's colour as floats, when it is a float texture.
    pub color_floats: Option<Vec<[f32; 4]>>,
    /// The sampler object bound to each unit (glBindSampler).
    pub unit_samplers: [u32; 16],
    /// Queries begun (glBeginQuery): target to query.
    pub active_queries: HashMap<u32, u32>,
    /// glBeginConditionalRender's query: draws only when it passed.
    pub conditional: Option<u32>,
    /// glRenderMode's selection and feedback (`select`).
    pub picking: super::select::Picking,
    /// The raster position's texture coordinates and clip w (what
    /// feedback gives of it).
    pub raster_extra: ([f32; 4], f32),
    /// glClipPlane's planes, in eye coordinates (`clip`).
    pub clip_planes: [[f32; 4]; super::clip::MAX_CLIP_PLANES],
    /// The samples past the first of the bound framebuffer when it is a
    /// multisample one (an object's, `framebuffer`, or a multisample
    /// window's); None single-sampled.
    pub sample_buffers: Option<Box<super::framebuffer::SampleBuffers>>,
    /// The window's samples a pixel (its pixel format's
    /// WGL_SAMPLES_ARB; 1: none), and its samples past the first while
    /// a framebuffer object is bound (as `window_framebuffer`).
    pub window_samples: u32,
    pub window_samples_kept: Option<Box<super::framebuffer::SampleBuffers>>,
    /// glSampleCoverage's value and invert, glSampleMaski's mask.
    pub sample_coverage: (f32, bool),
    pub sample_mask: u32,
    /// glProvokingVertex: flat values from each primitive's first
    /// vertex (GL_FIRST_VERTEX_CONVENTION) rather than its last.
    pub provoking_first: bool,
    /// glMapGrid's grids (`eval`).
    pub map_grid: super::eval::MapGrid,
    /// glListBase's base (GL_LIST_BIT's).
    pub list_base: u32,
    /// glPushAttrib's stack (`attrib`).
    pub attrib_stack: Vec<super::attrib::Pushed>,
    /// How the window's colour buffer was made, so a frame shown again
    /// unchanged is not shaded again (`replay`, #542).
    pub replay: super::replay::Replay,
}

impl Context {
    pub fn new(width: u32, height: u32) -> Self {
        let mut lights = [Light {
            enabled: false,
            ambient: [0.0, 0.0, 0.0, 1.0],
            diffuse: [0.0, 0.0, 0.0, 1.0],
            specular: [0.0, 0.0, 0.0, 1.0],
            position: [0.0, 0.0, 1.0, 0.0],
            attenuation: [1.0, 0.0, 0.0],
            spot_direction: [0.0, 0.0, -1.0],
            spot_exponent: 0.0,
            spot_cutoff: 180.0,
        }; 8];
        lights[0].diffuse = [1.0; 4];
        lights[0].specular = [1.0; 4];
        let mut context = Self {
            width: 0,
            height: 0,
            color: Vec::new(),
            depth: Vec::new(),
            error: GL_NO_ERROR,
            clear_color: [0.0; 4],
            clear_depth: 1.0,
            clear_stencil: 0,
            viewport: [0, 0, width as i32, height as i32],
            viewport_set: false,
            scissor: [0, 0, width as i32, height as i32],
            depth_range: (0.0, 1.0),
            matrix_mode: GL_MODELVIEW,
            modelview: vec![IDENTITY],
            projection: vec![IDENTITY],
            texture_matrix: vec![IDENTITY],
            enabled: HashMap::new(),
            depth_func: Compare::Less,
            depth_mask: true,
            blend: raster::Blend::default(),
            blend_color: [0.0; 4],
            cull_mode: GL_BACK,
            front_face: GL_CCW,
            shade_flat: false,
            alpha_func: Compare::Always,
            alpha_ref: 0.0,
            polygon_mode: [GL_FILL, GL_FILL],
            point_size: 1.0,
            current: GlVertex { position: [0.0, 0.0, 0.0, 1.0], color: [1.0; 4], texcoord: NO_TEXCOORD, normal: [0.0, 0.0, 1.0], multi: [NO_TEXCOORD; 7], fog: 0.0, edge: true },
            primitive: None,
            pending: Vec::new(),
            textures: HashMap::new(),
            proxies: HashMap::new(),
            bound_texture: 0,
            tex_env_mode: GL_MODULATE,
            tex_env_color: [0.0; 4],
            lights,
            material: Material::default(),
            back_material: Material::default(),
            light_two_side: false,
            light_model_ambient: [0.2, 0.2, 0.2, 1.0],
            color_material: (GL_FRONT_AND_BACK, GL_AMBIENT_AND_DIFFUSE),
            lists: HashMap::new(),
            recording: None,
            depth_of_calls: 0,
            objects: Objects::default(),
            array_buffer: 0,
            other_buffers: HashMap::new(),
            vertex_array: 0,
            default_vao: VertexArray::default(),
            program: 0,
            draw_framebuffer: 0,
            read_framebuffer: 0,
            renderbuffer: 0,
            window_framebuffer: None,
            uniform_buffers: vec![(0, 0, 0); 16],
            active_texture: 0,
            units: [0; 16],
            generic: [[0, 0, 0, 1.0f32.to_bits()]; MAX_ATTRIBS],
            version: (2, 1),
            core: false,
            polygon_offset: (0.0, 0.0),
            interpret: false,
            line_width: 1.0,
            raster_pos: Some(([0.0, 0.0, 0.0], [1.0; 4])),
            tex_units: vec![TexUnit::default(); 16],
            combine: Combine::default(),
            texgen: TexUnit::default().texgen,
            lod_bias: 0.0,
            bindings: HashMap::new(),
            fog: Fog::default(),
            stencil: Vec::new(),
            has_stencil: true,
            stencil_state: Stencil::default(),
            window_stencil: None,
            accum: Vec::new(),
            clear_accum: [0.0; 4],
            line_stipple: (1, 0xFFFF),
            polygon_stipple: vec![u32::MAX; 32],
            maps: HashMap::new(),
            logic_op: 0x1503,
            pixel_zoom: (1.0, 1.0),
            pixel_scale: [1.0; 4],
            pixel_bias: [0.0; 4],
            pixel_maps: super::pixels::PixelMaps::default(),
            window_draw_buffers: vec![GL_BACK],
            window_read_buffer: GL_BACK,
            extra_color: Vec::new(),
            color_floats: None,
            unit_samplers: [0; 16],
            active_queries: HashMap::new(),
            conditional: None,
            picking: super::select::Picking::default(),
            raster_extra: (NO_TEXCOORD, 1.0),
            clip_planes: [[0.0; 4]; super::clip::MAX_CLIP_PLANES],
            sample_buffers: None,
            window_samples: 1,
            window_samples_kept: None,
            sample_coverage: (1.0, false),
            sample_mask: u32::MAX,
            provoking_first: false,
            map_grid: super::eval::MapGrid::default(),
            list_base: 0,
            attrib_stack: Vec::new(),
            replay: super::replay::Replay::default(),
        };
        context.resize(width, height);
        context
    }

    /// Follow the window's size (the default framebuffer is the window's
    /// client area). The viewport follows it until the program sets one,
    /// as when a context is first made current.
    pub fn resize(&mut self, width: u32, height: u32) {
        // A framebuffer object is drawn into: the window's waits.
        if self.draw_framebuffer != 0 {
            return;
        }
        if (width, height) == (self.width, self.height) {
            return;
        }
        // A draw has the framebuffer (`Pass`): it changes size after.
        if self.color.len() != (self.width * self.height) as usize {
            return;
        }
        // The window's client size, any i32 a side: no larger than a
        // surface may be (#351).
        if !crate::win32::gfx::surface_fits(width.min(i32::MAX as u32) as i32, height.min(i32::MAX as u32) as i32) {
            return;
        }
        // What a pending clear leaves is what is kept; then what the
        // buffer holds has no name (#542).
        self.replay_materialize();
        self.replay.forget();
        let mut color = vec![0u32; (width * height) as usize];
        let mut depth = vec![1.0f32; (width * height) as usize];
        let mut stencil = vec![0u8; (width * height) as usize];
        let old_stencil = self.stencil.len() == self.color.len();
        // Keep what overlaps, bottom-aligned (OpenGL's origin).
        for y in 0..height.min(self.height) {
            for x in 0..width.min(self.width) {
                let from = ((self.height - 1 - y) * self.width + x) as usize;
                let to = ((height - 1 - y) * width + x) as usize;
                color[to] = self.color[from];
                depth[to] = self.depth[from];
                if old_stencil {
                    stencil[to] = self.stencil[from];
                }
            }
        }
        self.width = width;
        self.height = height;
        self.color = color;
        self.depth = depth;
        self.stencil = stencil;
        self.accum.clear();
        // A multisample window's samples: each as sample 0 now.
        self.sample_buffers = self.window_sample_planes(self.window_samples);
        if !self.viewport_set {
            self.viewport = [0, 0, width as i32, height as i32];
            self.scissor = [0, 0, width as i32, height as i32];
        }
    }

    /// Give the window `samples` samples a pixel (a multisample pixel
    /// format's WGL_SAMPLES_ARB; 0 or 1: one).
    pub fn set_window_samples(&mut self, samples: u32) {
        self.replay_materialize();
        self.replay.forget();
        self.window_samples = samples.max(1);
        let planes = self.window_sample_planes(self.window_samples);
        if self.draw_framebuffer == 0 {
            self.sample_buffers = planes;
        } else {
            self.window_samples_kept = planes;
        }
    }

    pub fn is_enabled(&self, cap: u32) -> bool {
        self.enabled.get(&cap).copied().unwrap_or(false)
    }

    /// GL_MULTISAMPLE, on unless disabled.
    pub fn multisample_enabled(&self) -> bool {
        self.enabled.get(&GL_MULTISAMPLE).copied().unwrap_or(true)
    }

    /// The samples a pixel the rasterizer covers one by one: the bound
    /// multisample framebuffer's with GL_MULTISAMPLE on, else 1.
    pub fn raster_samples(&self) -> u32 {
        match &self.sample_buffers {
            Some(s) if self.multisample_enabled() => s.count,
            _ => 1,
        }
    }

    /// Which samples a fragment may write besides those it covers:
    /// glSampleMaski's mask (GL_SAMPLE_MASK) and glSampleCoverage's
    /// (GL_SAMPLE_COVERAGE), when multisampling.
    pub fn coverage_mask(&self) -> u32 {
        let count = self.raster_samples();
        let full = if count >= 32 { u32::MAX } else { (1u32 << count) - 1 };
        if count <= 1 {
            return full;
        }
        let mut mask = full;
        if self.is_enabled(GL_SAMPLE_MASK) {
            mask &= self.sample_mask;
        }
        if self.is_enabled(GL_SAMPLE_COVERAGE) {
            let (value, invert) = self.sample_coverage;
            let m = samples_mask((value.clamp(0.0, 1.0) * count as f32).round() as u32);
            mask &= if invert { !m & full } else { m };
        }
        mask
    }

    pub(super) fn set_error(&mut self, error: u32) {
        if self.error == GL_NO_ERROR {
            self.error = error;
        }
    }

    pub fn take_error(&mut self) -> u32 {
        core::mem::replace(&mut self.error, GL_NO_ERROR)
    }

    fn stack(&mut self) -> &mut Vec<Matrix> {
        match self.matrix_mode {
            GL_PROJECTION => &mut self.projection,
            GL_TEXTURE => &mut self.texture_matrix,
            _ => &mut self.modelview,
        }
    }

    fn top(&mut self) -> &mut Matrix {
        let stack = self.stack();
        let last = stack.len() - 1;
        &mut stack[last]
    }

    /// Run or record a command.
    pub fn command(&mut self, cmd: Cmd) {
        if let Some((_, list, execute)) = &mut self.recording {
            let execute = *execute;
            list.push(cmd.clone());
            if !execute {
                return;
            }
        }
        self.execute(cmd);
    }

    /// glDeleteTextures: run at once, never compiled into a display list
    /// (OpenGL 2.1 section 5.4). A bound texture's binding goes back to 0.
    pub fn delete_textures(&mut self, names: &[u32]) {
        for &name in names.iter().filter(|n| **n != 0) {
            self.textures.remove(&name);
            if self.bound_texture == name {
                self.bound_texture = 0;
            }
            for unit in self.units.iter_mut().filter(|u| **u == name) {
                *unit = 0;
            }
            self.bindings.retain(|_, n| *n != name);
        }
    }

    pub fn new_list(&mut self, list: u32, execute: bool) {
        if list == 0 || self.recording.is_some() {
            self.set_error(if list == 0 { GL_INVALID_VALUE } else { GL_INVALID_OPERATION });
            return;
        }
        self.recording = Some((list, Vec::new(), execute));
    }

    pub fn end_list(&mut self) {
        match self.recording.take() {
            Some((list, cmds, _)) => {
                self.lists.insert(list, cmds);
            }
            None => self.set_error(GL_INVALID_OPERATION),
        }
    }

    pub(super) fn execute(&mut self, cmd: Cmd) {
        // Between glBegin and glEnd only vertex data is allowed.
        if self.primitive.is_some()
            && !matches!(
                cmd,
                Cmd::Vertex(_)
                    | Cmd::Color(_)
                    | Cmd::TexCoord(_)
                    | Cmd::Normal(_)
                    | Cmd::End
                    | Cmd::Material(..)
                    | Cmd::CallList(_)
                    | Cmd::CallLists(_)
                    | Cmd::Nop
                    | Cmd::MultiTexCoord(..)
                    | Cmd::FogCoord(_)
                    | Cmd::EdgeFlag(_)
                    | Cmd::EvalCoord(..)
                    | Cmd::EvalPoint(..)
            )
        {
            self.set_error(GL_INVALID_OPERATION);
            return;
        }
        match cmd {
            Cmd::Enable(cap, on) => {
                if (GL_LIGHT0..GL_LIGHT0 + 8).contains(&cap) {
                    self.lights[(cap - GL_LIGHT0) as usize].enabled = on;
                }
                if cap == GL_BLEND {
                    self.blend.enabled = on;
                }
                self.enabled.insert(cap, on);
            }
            Cmd::ClearColor(c) => self.clear_color = c.map(|v| v.clamp(0.0, 1.0)),
            Cmd::ClearDepth(d) => self.clear_depth = d.clamp(0.0, 1.0),
            Cmd::ClearStencil(s) => self.clear_stencil = s,
            Cmd::Clear(mask) => {
                // Selection and feedback draw nothing, clears included.
                if self.render_allowed() && !self.picking() {
                    // A multisample framebuffer's every sample (the
                    // accumulation buffer is one).
                    self.for_each_sample(|c| {
                        c.clear(mask);
                        c.clear_more(mask & !GL_ACCUM_BUFFER_BIT);
                    });
                    if mask & GL_ACCUM_BUFFER_BIT != 0 {
                        self.clear_accum_buffer();
                    }
                }
            }
            Cmd::Viewport(v) => {
                if v[2] < 0 || v[3] < 0 {
                    self.set_error(GL_INVALID_VALUE);
                } else {
                    self.viewport = v;
                    self.viewport_set = true;
                }
            }
            Cmd::Scissor(s) => self.scissor = s,
            Cmd::DepthRange(n, f) => self.depth_range = (n.clamp(0.0, 1.0), f.clamp(0.0, 1.0)),
            Cmd::MatrixMode(mode) => {
                if [GL_MODELVIEW, GL_PROJECTION, GL_TEXTURE].contains(&mode) {
                    self.matrix_mode = mode;
                } else {
                    self.set_error(GL_INVALID_ENUM);
                }
            }
            Cmd::LoadIdentity => *self.top() = IDENTITY,
            Cmd::LoadMatrix(m) => *self.top() = m,
            Cmd::MultMatrix(m) => {
                let top = self.top();
                *top = multiply(top, &m);
            }
            Cmd::PushMatrix => {
                let limit = if self.matrix_mode == GL_MODELVIEW { 32 } else { 4 };
                let stack = self.stack();
                if stack.len() >= limit {
                    self.set_error(GL_STACK_OVERFLOW);
                } else {
                    let top = *stack.last().unwrap_or(&IDENTITY);
                    stack.push(top);
                }
            }
            Cmd::PopMatrix => {
                let stack = self.stack();
                if stack.len() <= 1 {
                    self.set_error(GL_STACK_UNDERFLOW);
                } else {
                    stack.pop();
                }
            }
            Cmd::Begin(mode) => {
                if mode > GL_POLYGON {
                    self.set_error(GL_INVALID_ENUM);
                } else {
                    self.primitive = Some(mode);
                    self.pending.clear();
                }
            }
            Cmd::End => match self.primitive.take() {
                Some(mode) => {
                    let vertices = core::mem::take(&mut self.pending);
                    self.draw(mode, &vertices);
                }
                None => self.set_error(GL_INVALID_OPERATION),
            },
            Cmd::Vertex(p) => {
                self.current.position = p;
                if self.primitive.is_some() {
                    self.pending.push(self.current);
                }
            }
            Cmd::Color(c) => {
                self.current.color = c;
                if self.is_enabled(GL_COLOR_MATERIAL) {
                    self.track_color(c);
                }
            }
            Cmd::TexCoord(t) => self.current.texcoord = t,
            Cmd::Normal(n) => self.current.normal = n,
            Cmd::DepthFunc(f) => {
                if (0x200..0x208).contains(&f) {
                    self.depth_func = Compare::from_index(f - 0x200);
                } else {
                    self.set_error(GL_INVALID_ENUM);
                }
            }
            Cmd::DepthMask(on) => self.depth_mask = on,
            Cmd::ColorMask(m) => {
                self.blend.write_mask = m.iter().enumerate().map(|(i, &on)| u8::from(on) << i).sum();
            }
            Cmd::BlendFunc(src_rgb, dst_rgb, src_alpha, dst_alpha) => {
                let factors = [src_rgb, dst_rgb, src_alpha, dst_alpha].map(gl_factor);
                if factors.iter().any(Option::is_none) {
                    self.set_error(GL_INVALID_ENUM);
                } else {
                    let f = factors.map(|f| f.unwrap_or(Factor::One));
                    self.blend.src_rgb = f[0];
                    self.blend.dst_rgb = f[1];
                    self.blend.src_alpha = f[2];
                    self.blend.dst_alpha = f[3];
                }
            }
            Cmd::BlendEquation(mode) => {
                let op = match mode {
                    0x8006 => BlendOp::Add,
                    0x800A => BlendOp::Subtract,
                    0x800B => BlendOp::ReverseSubtract,
                    0x8007 => BlendOp::Min,
                    0x8008 => BlendOp::Max,
                    _ => return self.set_error(GL_INVALID_ENUM),
                };
                self.blend.op_rgb = op;
                self.blend.op_alpha = op;
            }
            Cmd::BlendColor(c) => self.blend_color = c,
            Cmd::CullFace(mode) => self.cull_mode = mode,
            Cmd::FrontFace(mode) => self.front_face = mode,
            Cmd::ShadeModel(mode) => self.shade_flat = mode == GL_FLAT,
            Cmd::AlphaFunc(f, reference) => {
                self.alpha_func = Compare::from_index(f.wrapping_sub(0x200));
                self.alpha_ref = reference.clamp(0.0, 1.0);
            }
            Cmd::PolygonMode(face, mode) => {
                if face == GL_FRONT || face == GL_FRONT_AND_BACK {
                    self.polygon_mode[0] = mode;
                }
                if face == GL_BACK || face == GL_FRONT_AND_BACK {
                    self.polygon_mode[1] = mode;
                }
            }
            Cmd::PointSize(size) => self.point_size = size,
            Cmd::LineWidth(w) => {
                if w <= 0.0 {
                    self.set_error(GL_INVALID_VALUE);
                } else {
                    self.line_width = w;
                }
            }
            Cmd::ActiveTexture(unit) => {
                let unit = unit.wrapping_sub(0x84C0);
                if unit as usize >= self.units.len() {
                    return self.set_error(GL_INVALID_ENUM);
                }
                self.units[self.active_texture as usize] = self.bound_texture;
                self.save_unit();
                self.active_texture = unit;
                self.bound_texture = self.units[unit as usize];
                self.load_unit();
            }
            Cmd::PolygonOffset(factor, units) => self.polygon_offset = (factor, units),
            Cmd::RasterPos(position) => self.set_raster_pos(position),
            Cmd::WindowPos(position) => self.set_window_pos(position),
            Cmd::DrawPixels(width, height, texels) => self.draw_pixels(width, height, &texels),
            Cmd::Bitmap(bitmap) => self.bitmap(&bitmap),
            Cmd::VertexAttrib(index, value) => {
                if let Some(slot) = self.generic.get_mut(index as usize) {
                    *slot = value;
                }
                // Attribute 0 is the vertex: it provokes one (compatibility).
                if index == 0 && self.primitive.is_some() {
                    self.current.position = value.map(f32::from_bits);
                    self.pending.push(self.current);
                }
            }
            Cmd::BindTexture(name) => {
                self.bound_texture = name;
                self.units[self.active_texture as usize] = name;
                if name != 0 {
                    let texture = self.textures.entry(name).or_default();
                    if texture.target == 0 {
                        texture.target = GL_TEXTURE_2D;
                    }
                }
            }
            Cmd::BindTextureTo(target, name) => self.bind_texture_to(target, name),
            Cmd::TexParameter(pname, value) => {
                let name = self.bound_texture;
                self.tex_parameter(name, pname, value);
            }
            Cmd::TexParameterOf(target, pname, value) => {
                let name = self.bound_to(target);
                self.tex_parameter(name, pname, value);
            }
            Cmd::TexEnv(pname, value) => match pname {
                GL_TEXTURE_ENV_MODE => self.tex_env_mode = value[0] as u32,
                GL_TEXTURE_ENV_COLOR => self.tex_env_color = value,
                0x8501 => self.lod_bias = value[0], // GL_TEXTURE_LOD_BIAS (GL_TEXTURE_FILTER_CONTROL)
                _ => {
                    if !self.combine.set(pname, value[0]) {
                        self.set_error(GL_INVALID_ENUM);
                    }
                }
            },
            Cmd::TexUpload(up) => {
                let name = self.bound_to(super::textures::binding_target(up.target));
                let texture = self.textures.entry(name).or_default();
                if texture.target == 0 {
                    texture.target = super::textures::binding_target(up.target);
                }
                let level0 = up.level == 0;
                if !texture.upload(*up) {
                    return self.set_error(GL_INVALID_VALUE);
                }
                if texture.auto_mipmap && level0 {
                    texture.generate_mipmaps();
                }
            }
            Cmd::TexLevelFormat(target, level, internal, border) => {
                let name = self.bound_to(target);
                self.textures.entry(name).or_default().set_level_format(level, internal, border);
            }
            Cmd::Error(error) => self.set_error(error),
            Cmd::TexImage(level, width, height, texels) => {
                let texture = self.textures.entry(self.bound_texture).or_default();
                texture.forget_level_format(level);
                texture.set_stencil(level as usize, None);
                // An image without a border (a bordered one is a TexUpload).
                texture.forget_border(level as usize);
                if level == 0 {
                    texture.width = width;
                    texture.height = height;
                    texture.texels = texels;
                    texture.depth = None;
                    texture.floats = None;
                    texture.layers = 1;
                    if texture.auto_mipmap {
                        texture.generate_mipmaps();
                    }
                } else {
                    // Mip levels: kept for explicit levels of detail
                    // (textureLod); drawing samples the base level.
                    let index = level as usize - 1;
                    if texture.levels.len() <= index {
                        texture.levels.resize(index + 1, (0, 0, Vec::new()));
                    }
                    texture.levels[index] = (width, height, texels);
                }
            }
            Cmd::TexSubImage(level, x, y, width, height, texels) => {
                let texture = self.textures.entry(self.bound_texture).or_default();
                // A bordered level: its offsets count from the border.
                if texture.border_of(level as usize) > 0 {
                    let internal = texture.internal;
                    let up = super::textures::TexUpload { target: super::textures::GL_TEXTURE_2D, level, internal, size: [width, height, 1], offset: Some([x, y, 0]), texels, floats: None, border: 0, stencil: None };
                    if !texture.upload(up) {
                        self.set_error(GL_INVALID_VALUE);
                    }
                    return;
                }
                let (tw, th, target) = match level {
                    0 => (texture.width, texture.height, &mut texture.texels),
                    l => match texture.levels.get_mut(l as usize - 1) {
                        Some((w, h, t)) => (*w, *h, t),
                        None => return self.set_error(GL_INVALID_VALUE),
                    },
                };
                if x < 0 || y < 0 || x as u32 + width > tw || y as u32 + height > th {
                    return self.set_error(GL_INVALID_VALUE);
                }
                let (w, h) = (width as usize, height as usize);
                if texels.len() < w * h {
                    return;
                }
                // The whole texture (each plane of a video's frame): the new
                // texels are its storage, with nothing copied; else row by
                // row. It is done with the process's lock held (#202).
                if (x, y, width, height) == (0, 0, tw, th) && target.len() == w * h {
                    let mut texels = texels;
                    texels.truncate(w * h);
                    *target = texels;
                    return;
                }
                for row in 0..h {
                    let at = (y as usize + row) * tw as usize + x as usize;
                    if let Some(to) = target.get_mut(at..at + w) {
                        to.copy_from_slice(&texels[row * w..row * w + w]);
                    }
                }
            }
            Cmd::Light(light, pname, value) => {
                let Some(index) = light.checked_sub(GL_LIGHT0).filter(|i| *i < 8) else {
                    return self.set_error(GL_INVALID_ENUM);
                };
                let modelview = *self.modelview.last().unwrap_or(&IDENTITY);
                let l = &mut self.lights[index as usize];
                match pname {
                    GL_AMBIENT => l.ambient = value,
                    GL_DIFFUSE => l.diffuse = value,
                    GL_SPECULAR => l.specular = value,
                    GL_POSITION => l.position = transform(&modelview, value),
                    GL_SPOT_DIRECTION => {
                        let d = transform(&modelview, [value[0], value[1], value[2], 0.0]);
                        l.spot_direction = [d[0], d[1], d[2]];
                    }
                    GL_SPOT_EXPONENT if (0.0..=128.0).contains(&value[0]) => l.spot_exponent = value[0],
                    GL_SPOT_CUTOFF if (0.0..=90.0).contains(&value[0]) || value[0] == 180.0 => l.spot_cutoff = value[0],
                    GL_CONSTANT_ATTENUATION | GL_LINEAR_ATTENUATION | GL_QUADRATIC_ATTENUATION if value[0] >= 0.0 => {
                        l.attenuation[(pname - GL_CONSTANT_ATTENUATION) as usize] = value[0];
                    }
                    GL_SPOT_EXPONENT | GL_SPOT_CUTOFF | GL_CONSTANT_ATTENUATION | GL_LINEAR_ATTENUATION | GL_QUADRATIC_ATTENUATION => {
                        self.set_error(GL_INVALID_VALUE)
                    }
                    _ => self.set_error(GL_INVALID_ENUM),
                }
            }
            Cmd::Material(face, pname, value) => {
                // GL_FRONT, GL_BACK or GL_FRONT_AND_BACK.
                let faces = [(GL_FRONT, &mut self.material), (GL_BACK, &mut self.back_material)];
                for (side, m) in faces {
                    if face != side && face != GL_FRONT_AND_BACK {
                        continue;
                    }
                    match pname {
                        GL_AMBIENT => m.ambient = value,
                        GL_DIFFUSE => m.diffuse = value,
                        GL_SPECULAR => m.specular = value,
                        GL_EMISSION => m.emission = value,
                        GL_SHININESS => m.shininess = value[0],
                        GL_COLOR_INDEXES => m.color_indexes = [value[0], value[1], value[2]],
                        GL_AMBIENT_AND_DIFFUSE => {
                            m.ambient = value;
                            m.diffuse = value;
                        }
                        _ => {}
                    }
                }
            }
            Cmd::LightModel(pname, value) => match pname {
                GL_LIGHT_MODEL_AMBIENT => self.light_model_ambient = value,
                GL_LIGHT_MODEL_TWO_SIDE => self.light_two_side = value[0] != 0.0,
                _ => {}
            },
            Cmd::ColorMaterial(face, mode) => self.color_material = (face, mode),
            Cmd::CallList(list) => {
                if self.depth_of_calls >= 64 {
                    return;
                }
                if let Some(cmds) = self.lists.get(&list).cloned() {
                    self.depth_of_calls += 1;
                    for cmd in cmds {
                        self.execute(cmd);
                    }
                    self.depth_of_calls -= 1;
                }
            }
            Cmd::CallLists(names) => {
                let base = self.list_base;
                for name in names {
                    self.execute(Cmd::CallList(base.wrapping_add(name)));
                }
            }
            Cmd::ListBase(base) => self.list_base = base,
            Cmd::PushAttrib(mask) => self.push_attrib(mask),
            Cmd::PopAttrib => self.pop_attrib(),
            Cmd::Draw(mode, vertices) => self.draw(mode, &vertices),
            Cmd::MultiTexCoord(unit, t) => match unit {
                0 => self.current.texcoord = t,
                u if (u as usize) <= self.current.multi.len() => self.current.multi[u as usize - 1] = t,
                _ => self.set_error(GL_INVALID_ENUM),
            },
            Cmd::Fog(pname, value) => {
                if !self.fog.set(pname, value) {
                    self.set_error(GL_INVALID_ENUM);
                }
            }
            Cmd::FogCoord(c) => self.current.fog = c,
            Cmd::TexGen(coord, pname, value) => self.tex_gen(coord, pname, value),
            Cmd::StencilFunc(face, func, reference, mask) => {
                for &f in super::fixed::faces(face) {
                    self.stencil_state.func[f] = func;
                    self.stencil_state.reference[f] = reference;
                    self.stencil_state.value_mask[f] = mask;
                }
            }
            Cmd::StencilOp(face, fail, depth_fail, pass) => {
                for &f in super::fixed::faces(face) {
                    self.stencil_state.ops[f] = [fail, depth_fail, pass];
                }
            }
            Cmd::StencilMask(face, mask) => {
                for &f in super::fixed::faces(face) {
                    self.stencil_state.write_mask[f] = mask;
                }
            }
            Cmd::Accum(op, value) => self.accum_op(op, value),
            Cmd::ClearAccum(c) => self.clear_accum = c.map(|v| v.clamp(-1.0, 1.0)),
            Cmd::LineStipple(factor, pattern) => self.line_stipple = (factor.clamp(1, 256), pattern),
            Cmd::PolygonStipple(rows) => self.polygon_stipple = rows,
            Cmd::LogicOp(op) => self.logic_op = op,
            Cmd::PixelZoom(x, y) => self.pixel_zoom = (x, y),
            Cmd::PixelTransfer(pname, value) => {
                let scales = [0x0D14, 0x0D18, 0x0D1A, 0x0D1C];
                let biases = [0x0D15, 0x0D19, 0x0D1B, 0x0D1D];
                if let Some(i) = scales.iter().position(|p| *p == pname) {
                    self.pixel_scale[i] = value;
                } else if let Some(i) = biases.iter().position(|p| *p == pname) {
                    self.pixel_bias[i] = value;
                } else {
                    // Others (the imaging subset's) are accepted
                    // without effect.
                    self.pixel_transfer(pname, value);
                }
            }
            Cmd::CopyPixels(x, y, width, height, kind) => self.copy_pixels(x, y, width, height, kind),
            Cmd::DrawBuffers(buffers) => self.set_draw_buffers(buffers),
            Cmd::ReadBuffer(buffer) => self.set_read_buffer(buffer),
            Cmd::InitNames => self.name_stack(None, false),
            Cmd::PushName(name) => self.name_stack(Some(name), true),
            Cmd::PopName => self.name_stack(None, true),
            Cmd::LoadName(name) => self.name_stack(Some(name), false),
            Cmd::PassThrough(value) => self.pass_through(value),
            Cmd::EdgeFlag(on) => self.current.edge = on,
            Cmd::ClipPlane(plane, equation) => self.set_clip_plane(plane, equation),
            Cmd::PixelMap(map, values) => {
                if let Err(e) = self.pixel_maps.set(map, &values) {
                    self.set_error(e);
                }
            }
            Cmd::DrawIndices(stencil, width, height, indices) => self.draw_indices(stencil, width, height, &indices),
            Cmd::DrawDepth(width, height, depths, stencil) => self.draw_depth(width, height, &depths, stencil.as_deref()),
            Cmd::Map(target, map) => match map {
                Ok(m) => {
                    self.maps.insert(target, m);
                }
                Err(e) => self.set_error(e),
            },
            Cmd::EvalCoord(u, v) => self.eval_coord(u, v),
            Cmd::EvalPoint(i, j) => self.eval_point(i, j),
            Cmd::MapGrid(u, v) => self.map_grid(u, v),
            Cmd::EvalMesh1(mode, i1, i2) => self.eval_mesh1(mode, i1, i2),
            Cmd::EvalMesh2(mode, i, j) => self.eval_mesh2(mode, i, j),
            Cmd::Nop => {}
        }
    }

    /// glGetMap's values of map `target` for `query`; None for a target
    /// or query there is not.
    pub fn map_values(&self, target: u32, query: u32) -> Option<Vec<f64>> {
        match self.maps.get(&target) {
            Some(m) => m.values(query),
            None => super::fixed::EvalMap::initial(target)?.values(query),
        }
    }

    /// glGetTexEnv's values: GL_TEXTURE_ENV's mode, colour and combiner
    /// state of the active unit, GL_TEXTURE_FILTER_CONTROL's level of
    /// detail bias.
    pub fn tex_env_values(&self, target: u32, pname: u32) -> Option<Vec<f32>> {
        Some(match (target, pname) {
            (0x2300, GL_TEXTURE_ENV_MODE) => vec![self.tex_env_mode as f32],
            (0x2300, GL_TEXTURE_ENV_COLOR) => self.tex_env_color.to_vec(),
            (0x2300, _) => vec![self.combine.get(pname)?],
            (0x8500, 0x8501) => vec![self.lod_bias],
            _ => return None,
        })
    }

    /// glGetTexGen's values of the active unit: a coordinate's mode, its
    /// object plane, its eye plane (in eye coordinates).
    pub fn tex_gen_values(&self, coord: u32, pname: u32) -> Option<Vec<f32>> {
        let g = self.texgen.get(coord.checked_sub(0x2000)? as usize)?;
        Some(match pname {
            0x2500 => vec![g.mode as f32],
            0x2501 => g.object_plane.to_vec(),
            0x2502 => g.eye_plane.to_vec(),
            _ => return None,
        })
    }

    /// glGetTexParameter's values of the texture bound to `target` on the
    /// active unit.
    pub fn tex_parameter_values(&self, target: u32, pname: u32) -> Option<Vec<f32>> {
        use super::fixed::{GL_TEXTURE_1D, GL_TEXTURE_3D, GL_TEXTURE_CUBE_MAP, GL_TEXTURE_RECTANGLE};
        // GL_TEXTURE_1D_ARRAY, GL_TEXTURE_2D_ARRAY, GL_TEXTURE_CUBE_MAP_ARRAY.
        let targets = [GL_TEXTURE_1D, GL_TEXTURE_2D, GL_TEXTURE_3D, GL_TEXTURE_CUBE_MAP, GL_TEXTURE_RECTANGLE, 0x8C18, 0x8C1A, 0x9009];
        if !targets.contains(&target) {
            return None;
        }
        let default = Texture::default();
        let t = self.textures.get(&self.bound_to(target)).unwrap_or(&default);
        let n = |v: u32| vec![v as f32];
        Some(match pname {
            GL_TEXTURE_MIN_FILTER => n(t.min_filter),
            GL_TEXTURE_MAG_FILTER => n(t.mag_filter),
            GL_TEXTURE_WRAP_S => n(t.wrap_s),
            GL_TEXTURE_WRAP_T => n(t.wrap_t),
            0x8072 => n(t.wrap_r), // GL_TEXTURE_WRAP_R
            GL_TEXTURE_BORDER_COLOR => t.border.to_vec(),
            0x8066 => vec![t.priority], // GL_TEXTURE_PRIORITY
            0x8067 => n(1),             // GL_TEXTURE_RESIDENT
            0x884C => n(t.compare_mode),
            0x884D => n(t.compare_func),
            0x813A => vec![t.lod[0]], // GL_TEXTURE_MIN_LOD
            0x813B => vec![t.lod[1]], // GL_TEXTURE_MAX_LOD
            0x8501 => vec![t.lod[2]], // GL_TEXTURE_LOD_BIAS
            0x813C => n(t.base_level),
            0x813D => n(t.max_level),
            0x8191 => n(u32::from(t.auto_mipmap)), // GL_GENERATE_MIPMAP
            _ => return None,
        })
    }

    /// glGetPolygonStipple's 128 bytes: 32 rows from the bottom, the
    /// leftmost pixel the most significant bit of a row's first byte.
    pub fn polygon_stipple_bytes(&self) -> Vec<u8> {
        (0..32).flat_map(|r| self.polygon_stipple.get(r).copied().unwrap_or(u32::MAX).to_be_bytes()).collect()
    }

    /// The texture bound to `target` on the active unit.
    pub fn bound_to(&self, target: u32) -> u32 {
        let target = super::textures::binding_target(target);
        if target == GL_TEXTURE_2D {
            return self.bound_texture;
        }
        self.bindings.get(&(self.active_texture, target)).copied().unwrap_or(0)
    }

    /// The texture bound to `target` on `unit`.
    pub fn bound_on(&self, unit: u32, target: u32) -> u32 {
        if target == GL_TEXTURE_2D {
            return self.texture_units().get(unit as usize).copied().unwrap_or(0);
        }
        self.bindings.get(&(unit, target)).copied().unwrap_or(0)
    }

    fn bind_texture_to(&mut self, target: u32, name: u32) {
        if target == GL_TEXTURE_2D {
            return self.execute(Cmd::BindTexture(name));
        }
        if !super::textures::is_target(target) {
            return self.set_error(GL_INVALID_ENUM);
        }
        if name == 0 {
            self.bindings.remove(&(self.active_texture, target));
            return;
        }
        let texture = self.textures.entry(name).or_default();
        if texture.target == 0 {
            texture.target = target;
        }
        self.bindings.insert((self.active_texture, target), name);
    }

    fn tex_parameter(&mut self, name: u32, pname: u32, value: [f32; 4]) {
        let texture = self.textures.entry(name).or_default();
        let v = value[0] as u32;
        match pname {
            GL_TEXTURE_MIN_FILTER => texture.min_filter = v,
            GL_TEXTURE_MAG_FILTER => texture.mag_filter = v,
            GL_TEXTURE_WRAP_S => texture.wrap_s = v,
            GL_TEXTURE_WRAP_T => texture.wrap_t = v,
            0x8072 => texture.wrap_r = v, // GL_TEXTURE_WRAP_R
            GL_TEXTURE_BORDER_COLOR => texture.border = value,
            0x884C => texture.compare_mode = v,     // GL_TEXTURE_COMPARE_MODE
            0x884D => texture.compare_func = v,     // GL_TEXTURE_COMPARE_FUNC
            0x813A => texture.lod[0] = value[0],    // GL_TEXTURE_MIN_LOD
            0x813B => texture.lod[1] = value[0],    // GL_TEXTURE_MAX_LOD
            0x8501 => texture.lod[2] = value[0],    // GL_TEXTURE_LOD_BIAS
            0x813C => texture.base_level = v,       // GL_TEXTURE_BASE_LEVEL
            0x813D => texture.max_level = v,        // GL_TEXTURE_MAX_LEVEL
            0x8066 => texture.priority = value[0].clamp(0.0, 1.0), // GL_TEXTURE_PRIORITY
            0x8191 => texture.auto_mipmap = v != 0, // GL_GENERATE_MIPMAP
            _ => {}
        }
    }

    /// glTexGen: a coordinate's mode or plane (an eye plane in eye
    /// coordinates: times the inverse of the modelview matrix now).
    fn tex_gen(&mut self, coord: u32, pname: u32, value: [f32; 4]) {
        let inverse = super::shading::invert(self.modelview.last().unwrap_or(&IDENTITY));
        let Some(g) = coord.checked_sub(0x2000).and_then(|i| self.texgen.get_mut(i as usize)) else {
            return self.set_error(GL_INVALID_ENUM);
        };
        match pname {
            0x2500 => g.mode = value[0] as u32,
            0x2501 => g.object_plane = value,
            0x2502 => g.eye_plane = core::array::from_fn(|j| (0..4).map(|i| value[i] * inverse[j * 4 + i]).sum()),
            _ => self.set_error(GL_INVALID_ENUM),
        }
    }

    /// The active unit's state into `tex_units`.
    pub(super) fn save_unit(&mut self) {
        let unit = self.live_unit();
        if let Some(slot) = self.tex_units.get_mut(self.active_texture as usize) {
            *slot = unit;
        }
    }

    /// The active unit's state from `tex_units`.
    pub(super) fn load_unit(&mut self) {
        let Some(unit) = self.tex_units.get(self.active_texture as usize).cloned() else { return };
        self.tex_env_mode = unit.env_mode;
        self.tex_env_color = unit.env_color;
        self.combine = unit.combine;
        self.texgen = unit.texgen;
        self.texture_matrix = unit.matrix;
        self.lod_bias = unit.lod_bias;
        for (cap, on) in super::fixed::UNIT_CAPS.iter().zip(unit.caps) {
            self.enabled.insert(*cap, on);
        }
    }

    fn live_unit(&self) -> TexUnit {
        TexUnit {
            env_mode: self.tex_env_mode,
            env_color: self.tex_env_color,
            combine: self.combine,
            texgen: self.texgen,
            matrix: self.texture_matrix.clone(),
            caps: super::fixed::UNIT_CAPS.map(|cap| self.is_enabled(cap)),
            lod_bias: self.lod_bias,
        }
    }

    /// Unit `i`'s fixed-function state.
    pub fn unit_state(&self, i: usize) -> TexUnit {
        if i == self.active_texture as usize {
            return self.live_unit();
        }
        self.tex_units.get(i).cloned().unwrap_or_default()
    }


    fn track_color(&mut self, c: [f32; 4]) {
        match self.color_material.1 {
            GL_AMBIENT => self.material.ambient = c,
            GL_DIFFUSE => self.material.diffuse = c,
            GL_SPECULAR => self.material.specular = c,
            GL_EMISSION => self.material.emission = c,
            _ => {
                self.material.ambient = c;
                self.material.diffuse = c;
            }
        }
    }

    /// The scissor rectangle (if enabled) in top-down pixels, within the
    /// framebuffer.
    pub(super) fn clip_rect(&self) -> raster::Rect {
        let all = raster::Rect::new(0, 0, self.width as i32, self.height as i32);
        if !self.is_enabled(GL_SCISSOR_TEST) {
            return all;
        }
        let [x, y, w, h] = self.scissor;
        let top = self.height as i32 - (y + h);
        all.intersect(&raster::Rect::new(x, top, x + w, top + h))
    }

    /// A clear of at least this many pixels is filled on several
    /// processors.
    const CLEAR_PARALLEL_PIXELS: usize = 256 * 1024;

    fn clear(&mut self, mask: u32) {
        let rect = self.clip_rect();
        let color = raster::pack_argb(self.clear_color);
        let write = self.blend.write_mask;
        let (x0, x1) = (rect.x0.max(0) as usize, rect.x1.max(0) as usize);
        if x1 <= x0 {
            return;
        }
        // A row at a time, filled: a 1080p clear was a pixel at a time,
        // 1.5 ms of the process's lock in each of VLC's frames (#202). A
        // big one is filled in bands of rows on the processors.
        let width = self.width as usize;
        let (y0, y1) = (rect.y0.max(0) as usize, (rect.y1.max(0) as usize).min(self.height as usize));
        let color_too = mask & GL_COLOR_BUFFER_BIT != 0;
        let depth_too = mask & GL_DEPTH_BUFFER_BIT != 0 && self.depth_mask;
        let threads = crate::platform::parallel::threads();
        if write == 0xF && threads > 1 && y1 > y0 && (x1 - x0) * (y1 - y0) >= Self::CLEAR_PARALLEL_PIXELS && x1 <= width && self.color.len() >= y1 * width && self.depth.len() >= y1 * width {
            let per = (y1 - y0).div_ceil(threads * 2).max(8);
            let colors = self.color[y0 * width..y1 * width].chunks_mut(per * width);
            let depths = self.depth[y0 * width..y1 * width].chunks_mut(per * width);
            let parts: Vec<std::sync::Mutex<Option<(&mut [u32], &mut [f32])>>> = colors.zip(depths).map(|p| std::sync::Mutex::new(Some(p))).collect();
            let clear_depth = self.clear_depth;
            crate::platform::parallel::run(parts.len(), &|i| {
                let Some((colors, depths)) = parts[i].lock().unwrap_or_else(|p| p.into_inner()).take() else { return };
                let _doing = std::doing("gl clear");
                for (colors, depths) in colors.chunks_mut(width).zip(depths.chunks_mut(width)) {
                    if color_too {
                        colors[x0..x1].fill(color);
                    }
                    if depth_too {
                        depths[x0..x1].fill(clear_depth);
                    }
                }
            });
            return;
        }
        for y in rect.y0.max(0)..rect.y1 {
            let row = y as usize * self.width as usize;
            let span = row + x0..row + x1;
            if mask & GL_COLOR_BUFFER_BIT != 0 {
                if let Some(pixels) = self.color.get_mut(span.clone()) {
                    if write == 0xF {
                        pixels.fill(color);
                    } else {
                        for pixel in pixels {
                            let old = raster::unpack_argb(*pixel);
                            let mut new = self.clear_color;
                            for (c, value) in new.iter_mut().enumerate() {
                                if write & (1 << c) == 0 {
                                    *value = old[c];
                                }
                            }
                            *pixel = raster::pack_argb(new);
                        }
                    }
                }
            }
            if mask & GL_DEPTH_BUFFER_BIT != 0 && self.depth_mask {
                if let Some(depth) = self.depth.get_mut(span) {
                    depth.fill(self.clear_depth);
                }
            }
        }
    }

    /// glGetMaterial: `face`'s (GL_FRONT or GL_BACK) material parameter
    /// `pname`; None for any other face or parameter (GL_INVALID_ENUM).
    pub fn material_values(&self, face: u32, pname: u32) -> Option<Vec<f32>> {
        let m = match face {
            GL_FRONT => &self.material,
            GL_BACK => &self.back_material,
            _ => return None,
        };
        Some(match pname {
            GL_AMBIENT => m.ambient.to_vec(),
            GL_DIFFUSE => m.diffuse.to_vec(),
            GL_SPECULAR => m.specular.to_vec(),
            GL_EMISSION => m.emission.to_vec(),
            GL_SHININESS => vec![m.shininess],
            GL_COLOR_INDEXES => m.color_indexes.to_vec(),
            _ => return None,
        })
    }

    /// glGetLight's values of light `light` (GL_LIGHT0 on) for `pname`:
    /// the position and spot direction in eye coordinates. None for a
    /// light or name there is not.
    pub fn light_values(&self, light: u32, pname: u32) -> Option<Vec<f32>> {
        let l = self.lights.get(light.checked_sub(GL_LIGHT0)? as usize)?;
        Some(match pname {
            GL_AMBIENT => l.ambient.to_vec(),
            GL_DIFFUSE => l.diffuse.to_vec(),
            GL_SPECULAR => l.specular.to_vec(),
            GL_POSITION => l.position.to_vec(),
            GL_SPOT_DIRECTION => l.spot_direction.to_vec(),
            GL_SPOT_EXPONENT => vec![l.spot_exponent],
            GL_SPOT_CUTOFF => vec![l.spot_cutoff],
            GL_CONSTANT_ATTENUATION | GL_LINEAR_ATTENUATION | GL_QUADRATIC_ATTENUATION => {
                vec![l.attenuation[(pname - GL_CONSTANT_ATTENUATION) as usize]]
            }
            _ => return None,
        })
    }

    /// Whether the fixed function lights back faces on their own
    /// (lighting on, GL_LIGHT_MODEL_TWO_SIDE).
    pub fn two_sided_lighting(&self) -> bool {
        self.light_two_side && self.is_enabled(GL_LIGHTING)
    }

    /// The colour lighting gives a vertex (eye-space position and normal).
    pub(super) fn light(&self, eye: [f32; 4], normal: [f32; 3], color: [f32; 4]) -> [f32; 4] {
        self.light_face(true, eye, normal, color)
    }

    /// The colour lighting gives a vertex's front (`front`) or back
    /// face: the back by the back material, its normal turned around.
    pub(super) fn light_face(&self, front: bool, eye: [f32; 4], normal: [f32; 3], color: [f32; 4]) -> [f32; 4] {
        let (m, normal) = if front { (&self.material, normal) } else { (&self.back_material, normal.map(|n| -n)) };
        // glColorMaterial's face.
        let tracks = self.is_enabled(GL_COLOR_MATERIAL) && (self.color_material.0 == GL_FRONT_AND_BACK || self.color_material.0 == if front { GL_FRONT } else { GL_BACK });
        let (ambient_m, diffuse_m) = if tracks {
            match self.color_material.1 {
                GL_AMBIENT => (color, m.diffuse),
                GL_DIFFUSE => (m.ambient, color),
                GL_AMBIENT_AND_DIFFUSE => (color, color),
                _ => (m.ambient, m.diffuse),
            }
        } else {
            (m.ambient, m.diffuse)
        };
        let mut out = [0.0f32; 4];
        for c in 0..3 {
            out[c] = m.emission[c] + ambient_m[c] * self.light_model_ambient[c];
        }
        let eye3 = if eye[3] != 0.0 { [eye[0] / eye[3], eye[1] / eye[3], eye[2] / eye[3]] } else { [eye[0], eye[1], eye[2]] };
        for light in self.lights.iter().filter(|l| l.enabled) {
            let (to_light, attenuation) = if light.position[3] == 0.0 {
                (normalize3([light.position[0], light.position[1], light.position[2]]), 1.0)
            } else {
                let p = [light.position[0] / light.position[3], light.position[1] / light.position[3], light.position[2] / light.position[3]];
                let d = [p[0] - eye3[0], p[1] - eye3[1], p[2] - eye3[2]];
                let distance = dot3(d, d).sqrt();
                let [k0, k1, k2] = light.attenuation;
                (normalize3(d), 1.0 / (k0 + k1 * distance + k2 * distance * distance).max(1e-6))
            };
            let attenuation = attenuation * light.spot(to_light);
            let diffuse = dot3(normal, to_light).max(0.0);
            let specular = if diffuse > 0.0 {
                // The infinite viewer: half vector of the light and +z.
                let half = normalize3([to_light[0], to_light[1], to_light[2] + 1.0]);
                let n_dot_h = dot3(normal, half).max(0.0);
                if m.shininess > 0.0 { n_dot_h.powf(m.shininess) } else { 1.0 }
            } else {
                0.0
            };
            for c in 0..3 {
                out[c] += attenuation
                    * (light.ambient[c] * ambient_m[c] + diffuse * light.diffuse[c] * diffuse_m[c] + specular * light.specular[c] * m.specular[c]);
            }
        }
        out[3] = diffuse_m[3];
        out.map(|v| v.clamp(0.0, 1.0))
    }

    /// The vertex stage: clip position, and the values to interpolate
    /// (colour, texture coordinates; `fixed_draw` has their layout).
    fn transform_vertex(&self, v: &GlVertex) -> Vertex {
        self.transform_vertex_in(v, &self.fixed_layout(1, false))
    }

    fn setup(&self) -> Setup {
        let mut setup = Setup::new(Convention::OpenGl, self.width, self.height);
        let [x, y, w, h] = self.viewport;
        setup.viewport = Viewport {
            x: x as f32,
            y: (self.height as i32 - (y + h)) as f32,
            width: w as f32,
            height: h as f32,
            min_depth: self.depth_range.0,
            max_depth: self.depth_range.1,
        };
        setup.clip = self.clip_rect();
        setup.front_ccw = self.front_face != GL_CW;
        setup.cull = if self.is_enabled(GL_CULL_FACE) {
            match self.cull_mode {
                GL_FRONT => Cull::Front,
                GL_FRONT_AND_BACK => Cull::Both,
                _ => Cull::Back,
            }
        } else {
            Cull::None
        };
        if self.shade_flat {
            setup.flat = vec![true, true, true, true];
        }
        setup.samples = self.raster_samples();
        setup
    }

    pub(super) fn transform_vertex_public(&self, v: &GlVertex) -> Vertex {
        self.transform_vertex(v)
    }

    pub(super) fn setup_public(&self) -> Setup {
        self.setup()
    }

    /// Draw a primitive of OpenGL vertices.
    pub fn draw(&mut self, mode: u32, vertices: &[GlVertex]) {
        if self.program_active() {
            let generic = self.generic;
            let shaded: Vec<super::shading::ShadedVertex> = vertices
                .iter()
                .enumerate()
                .map(|(i, v)| super::shading::ShadedVertex { fixed: *v, generic, id: i as u32, instance: 0 })
                .collect();
            return self.draw_program(mode, &shaded);
        }
        let layout = self.fixed_layout(1, false);
        let transformed: Vec<Vertex> = vertices.iter().map(|v| self.transform_vertex_in(v, &layout)).collect();
        let setup = self.setup();
        let sizes = vec![self.point_size; transformed.len()];
        let extras = self.fixed_extras(vertices);
        self.rasterize_with(mode, transformed, sizes, setup, None, extras);
    }

    /// The fixed function's clip distances (eye coordinates against the
    /// user planes enabled) and edge flags of a draw's vertices.
    pub(super) fn fixed_extras(&self, vertices: &[GlVertex]) -> super::clip::Extras {
        let planes = self.clip_planes_enabled();
        let modelview = self.modelview.last().unwrap_or(&IDENTITY);
        let distances = if planes != 0 { vertices.iter().map(|v| self.eye_distances(planes, transform(modelview, v.position))).collect() } else { Vec::new() };
        let edges = if vertices.iter().any(|v| !v.edge) { vertices.iter().map(|v| v.edge).collect() } else { Vec::new() };
        super::clip::Extras { planes, distances, edges, two_side: self.two_sided_lighting(), back: Vec::new() }
    }

    /// Assemble `mode`'s primitives from transformed vertices and draw
    /// them, shading fragments with `program` (else the fixed function).
    pub(super) fn rasterize_with(&mut self, mode: u32, transformed: Vec<Vertex>, sizes: Vec<f32>, setup: Setup, program: Option<Box<FragmentProgram>>, extras: super::clip::Extras) {
        if let Some(mut pass) = self.begin_pass(mode, transformed, sizes, setup, program, extras) {
            pass.run();
            pass.finish(self);
        }
    }

    /// Take a draw out of the context (its framebuffer and textures go
    /// with it): `Pass::run` draws it without the context, so without the
    /// process's lock (#161); `Pass::finish` puts the result back. None
    /// for a mode that is not one (GL_INVALID_ENUM).
    pub(super) fn begin_pass(&mut self, mode: u32, mut transformed: Vec<Vertex>, mut sizes: Vec<f32>, mut setup: Setup, program: Option<Box<FragmentProgram>>, extras: super::clip::Extras) -> Option<Pass> {
        let n = transformed.len();
        // Triangles as (a, b, c, provoking): the provoking vertex by
        // glProvokingVertex (GL_QUADS_FOLLOW_PROVOKING_VERTEX_CONVENTION
        // is true: quads follow it too; a polygon's is its first either
        // way).
        let first = self.provoking_first;
        let pick = |f: usize, l: usize| if first { f } else { l };
        let mut triangles: Vec<(usize, usize, usize, usize)> = Vec::new();
        let mut lines: Vec<(usize, usize)> = Vec::new();
        let mut points: Vec<usize> = Vec::new();
        match mode {
            GL_POINTS => points.extend(0..n),
            GL_LINES => lines.extend((0..n / 2).map(|i| (2 * i, 2 * i + 1))),
            GL_LINE_STRIP => lines.extend((1..n).map(|i| (i - 1, i))),
            GL_LINE_LOOP => {
                lines.extend((1..n).map(|i| (i - 1, i)));
                if n > 1 {
                    lines.push((n - 1, 0));
                }
            }
            GL_TRIANGLES => triangles.extend((0..n / 3).map(|i| (3 * i, 3 * i + 1, 3 * i + 2, pick(3 * i, 3 * i + 2)))),
            GL_TRIANGLE_STRIP => {
                for i in 2..n {
                    // Every other triangle swapped to keep the winding.
                    if i % 2 == 0 {
                        triangles.push((i - 2, i - 1, i, pick(i - 2, i)));
                    } else {
                        triangles.push((i - 1, i - 2, i, pick(i - 2, i)));
                    }
                }
            }
            GL_TRIANGLE_FAN => triangles.extend((2..n).map(|i| (0, i - 1, i, pick(i - 1, i)))),
            GL_QUADS => {
                for q in 0..n / 4 {
                    let b = q * 4;
                    let p = pick(b, b + 3);
                    triangles.push((b, b + 1, b + 2, p));
                    triangles.push((b, b + 2, b + 3, p));
                }
            }
            GL_QUAD_STRIP => {
                for q in 0..(n.saturating_sub(2)) / 2 {
                    let b = q * 2;
                    let p = pick(b, b + 3);
                    triangles.push((b, b + 1, b + 3, p));
                    triangles.push((b, b + 3, b + 2, p));
                }
            }
            GL_POLYGON => triangles.extend((2..n).map(|i| (0, i - 1, i, 0))),
            _ => {
                self.set_error(GL_INVALID_ENUM);
                return None;
            }
        }
        if self.picking() {
            let fixed = !self.program_active();
            self.pick(mode, &transformed, fixed, &extras);
            return None;
        }
        if !self.render_allowed() {
            return None;
        }
        self.count_primitives((triangles.len() + lines.len() + points.len()) as u64);
        // User clip planes, and polygons drawn as their edges or
        // vertices: the primitives taken whole and clipped here.
        // Two-sided lighting too: a polygon's colour by its facing.
        let mut independent_lines = mode == GL_LINES;
        let (mut point_info, mut line_info) = (Vec::new(), Vec::new());
        if extras.planes != 0 || (!triangles.is_empty() && (self.polygon_mode != [GL_FILL, GL_FILL] || extras.two_side)) {
            let a = self.assemble(mode, &transformed, &sizes, &setup.flat, &extras);
            independent_lines |= !triangles.is_empty();
            (transformed, sizes, points, lines, triangles, point_info, line_info) = (a.vertices, a.sizes, a.points, a.lines, a.triangles, a.point_info, a.line_info);
            // Culled already.
            setup.cull = Cull::None;
        }
        // glPolygonOffset of filled polygons (GL_POLYGON_OFFSET_FILL):
        // the units in steps of a 24-bit depth buffer, and the factor
        // times each triangle's depth slope (the rasterizer's).
        if self.is_enabled(super::clip::GL_POLYGON_OFFSET_FILL) {
            setup.depth_bias = self.polygon_offset.1 / super::clip::DEPTH_RESOLUTION;
            setup.slope_bias = self.polygon_offset.0;
        }
        let mut pass = Pass {
            target: Target::new(self, program, &setup),
            transformed,
            sizes,
            setup,
            points,
            lines,
            triangles,
            size: (self.width, self.height),
            line_width: self.line_width,
            point_info,
            line_info,
            independent_lines,
            line_provoking: usize::from(!first),
            skip: false,
        };
        // Its pixels may be there already: the same draw after the same
        // clear as the frame shown (#542).
        let window = self.draw_framebuffer == 0 && self.window_framebuffer.is_none();
        let key = (window && self.replay.wants_key()).then(|| pass.frame_key()).flatten();
        // (A framebuffer object's draw leaves the window's buffer alone.)
        if window {
            pass.skip = self.replay_draw(key, &mut pass.target.color);
        }
        Some(pass)
    }

    /// The colour at (x, y) from the bottom-left, for glReadPixels.
    pub fn read(&self, x: i32, y: i32) -> Option<[f32; 4]> {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return None;
        }
        let row = self.height as i32 - 1 - y;
        let at = (row as u32 * self.width + x as u32) as usize;
        match &self.sample_buffers {
            // A multisample framebuffer reads resolved: the samples'
            // average.
            Some(s) => Some(super::framebuffer::average(core::iter::once(self.color.get(at).copied()).chain(s.planes.iter().map(|p| p.color.get(at).copied())))),
            None => Some(raster::unpack_argb(*self.color.get(at)?)),
        }
    }

    pub fn read_depth(&self, x: i32, y: i32) -> Option<f32> {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return None;
        }
        let row = self.height as i32 - 1 - y;
        Some(self.depth[(row as u32 * self.width + x as u32) as usize])
    }
}

fn gl_factor(f: u32) -> Option<Factor> {
    Some(match f {
        0 => Factor::Zero,
        1 => Factor::One,
        0x0300 => Factor::SrcColor,
        0x0301 => Factor::InvSrcColor,
        0x0302 => Factor::SrcAlpha,
        0x0303 => Factor::InvSrcAlpha,
        0x0304 => Factor::DstAlpha,
        0x0305 => Factor::InvDstAlpha,
        0x0306 => Factor::DstColor,
        0x0307 => Factor::InvDstColor,
        0x0308 => Factor::SrcAlphaSaturate,
        0x8001 => Factor::Constant,
        0x8002 => Factor::InvConstant,
        0x8003 => Factor::ConstantAlpha,
        0x8004 => Factor::InvConstantAlpha,
        _ => return None,
    })
}

#[cfg(test)]
thread_local! {
    /// Draws `Pass::rect` drew (for tests).
    pub(super) static RECTS: core::cell::Cell<u32> = const { core::cell::Cell::new(0) };
}

/// A draw taken out of its context (`Context::begin_pass`): the
/// primitives, and the framebuffer and textures they are drawn into. It
/// owns all it reads, so it is drawn without the process's state.
pub(super) struct Pass {
    target: Target,
    transformed: Vec<Vertex>,
    sizes: Vec<f32>,
    setup: Setup,
    /// The vertices drawn as points.
    points: Vec<usize>,
    lines: Vec<(usize, usize)>,
    triangles: Vec<(usize, usize, usize, usize)>,
    /// The context's size when the pass began.
    size: (u32, u32),
    line_width: f32,
    /// Each point's and line's depth offset and facing (`clip::
    /// Assembled`); empty: none, and front.
    point_info: Vec<(f32, bool)>,
    line_info: Vec<(f32, bool)>,
    /// GL_LINES (the line stipple starts anew each line).
    independent_lines: bool,
    /// The end of a line its flat values come from (0 first, 1 last:
    /// glProvokingVertex).
    line_provoking: usize,
    /// Its pixels are in the framebuffer already (`replay`): not drawn.
    skip: bool,
}

impl Pass {
    /// Draw it.
    pub(super) fn run(&mut self) {
        if self.skip {
            return;
        }
        let _timer = super::profile::Timer::start(super::profile::Counter::RunUs);
        if super::profile::on() {
            super::profile::add(super::profile::Counter::Triangles, self.triangles.len() as u64);
            let t = &self.target;
            super::profile::describe(|| format!("clip {:?} extra {} samples {} depth {:?} blend {:?} {}", self.setup.clip, t.extra.is_some(), t.samples.is_some(), t.depth_test, t.blend, t.program.as_ref().map_or(String::new(), |p| p.describe())));
        }
        // The whole-rectangle path draws plain draws only (no stencil,
        // fog, stipple, logic op, more draw buffers, special textures).
        let plain = self.target.extra.is_none() && self.target.samples.is_none() && self.target.program.as_ref().is_none_or(|p| p.plain);
        if plain && self.rect() {
            super::profile::add(super::profile::Counter::Rects, 1);
            return;
        }
        let Pass { target, transformed, sizes, setup, points, lines, triangles, size, line_width, point_info, line_info, independent_lines, line_provoking, skip: _ } = self;
        if let Some(extra) = target.extra.as_mut() {
            extra.triangles = false;
        }
        // A program that runs a quad at a time gets its fragments by 2x2
        // quad: a triangle's (#323), a line's and a point's (#334). Each
        // primitive's quads are shaded before the next one's begin (its
        // depth offset, and the order fragments of a pixel are merged in).
        let mut pending = target.program.as_ref().is_some_and(|p| p.quad.is_some()).then(|| raster::quads::Quads::new(setup.clip));
        for (n, &i) in points.iter().enumerate() {
            let size = sizes.get(i).copied().unwrap_or(1.0);
            let (offset, front) = point_info.get(n).copied().unwrap_or((0.0, true));
            target.depth_offset = offset;
            raster::point_facing(setup, &transformed[i], size, front, &mut |f| target.gather(&mut pending, f, None));
            target.flush(&mut pending, None);
        }
        let wide = line_width.round().max(1.0) as i32;
        let stipple = target.extra.as_ref().and_then(|e| e.line_stipple);
        // The stipple's pixel count: along a strip, anew each line of
        // GL_LINES.
        let mut count = 0u32;
        // A wide line's copies come one after another, each crossing the
        // pairs of rows the others do: gathered across rows, they fill the
        // same quads (#346).
        if let Some(quads) = pending.as_mut() {
            quads.set_spanning(wide > 1);
        }
        for (line, &(a, b)) in lines.iter().enumerate() {
            let (offset, front) = line_info.get(line).copied().unwrap_or((0.0, true));
            target.depth_offset = offset;
            if *independent_lines {
                count = 0;
            }
            let start = count;
            // A wider line: the line again, moved across its direction.
            let (pa, pb) = (&transformed[a], &transformed[b]);
            let w = |p: &Vertex| if p.position[3].abs() > 1e-6 { p.position[3] } else { 1.0 };
            let dx = (pb.position[0] / w(pb) - pa.position[0] / w(pa)) * size.0 as f32;
            let dy = (pb.position[1] / w(pb) - pa.position[1] / w(pa)) * size.1 as f32;
            let along_x = dx.abs() >= dy.abs();
            for k in 0..wide {
                let shift = k - (wide - 1) / 2;
                let mut n = start;
                // The stipple counts the line's fragments as they are
                // rasterized, before any is shaded.
                let mut draw = |f: &raster::Fragment| {
                    let on = stipple.is_none_or(|(factor, pattern)| super::fixed::line_stipple(factor, pattern, n));
                    n += 1;
                    if on {
                        target.gather(&mut pending, f, None);
                    }
                };
                if shift == 0 {
                    raster::line_facing(setup, pa, pb, *line_provoking, front, &mut draw);
                } else {
                    let mut s = setup.clone();
                    if along_x {
                        s.viewport.y += shift as f32;
                    } else {
                        s.viewport.x += shift as f32;
                    }
                    raster::line_facing(&s, pa, pb, *line_provoking, front, &mut draw);
                }
                count = count.max(n);
            }
            // A wide line's copies are rows (or columns) next to each
            // other, so their fragments share quads: shaded together, at
            // the end of the line (before the next one's depth offset).
            target.flush(&mut pending, None);
        }
        if let Some(quads) = pending.as_mut() {
            quads.set_spanning(false);
        }
        // Filled polygons' offset is the rasterizer's (Setup::depth_bias).
        target.depth_offset = 0.0;
        if let Some(extra) = target.extra.as_mut() {
            extra.triangles = true;
        }
        for &(a, b, c, provoking) in triangles.iter() {
            // A quad's first triangle leaves out its provoking (last)
            // vertex: its third corner takes that vertex's flat values.
            let stand_in;
            let (index, third) = match [a, b, c].iter().position(|&i| i == provoking) {
                Some(index) => (index, &transformed[c]),
                None => {
                    stand_in = with_flat_values(&transformed[c], &transformed[provoking], &setup.flat);
                    (2, &stand_in)
                }
            };
            let corners = [&transformed[a], &transformed[b], third];
            // A neighbour pixel's values, for derivatives (mip levels).
            let plane = raster::Plane::new(&setup.viewport, corners);
            raster::triangle(setup, corners, index, &mut |f| target.gather(&mut pending, f, plane.as_ref()));
            target.flush(&mut pending, plane.as_ref());
        }
    }

    /// Draw it as a whole rectangle in integers (`FragmentProgram::
    /// fill_rect`), when it is one: two triangles that tile an upright
    /// rectangle with their corners at its corners and no perspective (a
    /// video's frame, a picture), shaded by an affine program and written
    /// as they are (no depth or alpha test, no blending). False, with
    /// nothing drawn, when it is not.
    fn rect(&mut self) -> bool {
        // OTW_TRACE_GL_FRAMES: why a draw is not one (when that changes).
        fn no(why: &'static str) -> bool {
            static LAST: std::sync::Mutex<&'static str> = std::sync::Mutex::new("-");
            if super::api::frames::trace() {
                let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
                if *last != why {
                    *last = why;
                    match why {
                        "" => eprintln!("[gl frames] draws are whole rectangles in integers"),
                        why => eprintln!("[gl frames] a draw is not a whole rectangle: {why}"),
                    }
                }
            }
            false
        }
        let Pass { target, transformed, setup, points, lines, triangles, .. } = self;
        if !points.is_empty() || !lines.is_empty() || triangles.len() != 2 || setup.cull == Cull::Both || setup.wireframe {
            return no("not two triangles alone");
        }
        if target.depth_test.is_some() || target.alpha_test.is_some() || target.blend.enabled || target.blend.write_mask & 0xF != 0xF || target.texture.is_some() {
            return no("depth, alpha test, blending or texturing");
        }
        let Some(program) = &target.program else { return no("no fragment program") };
        // The corners on the screen, all at the same w.
        let corner = |i: usize| -> Option<(f32, f32)> { raster::on_screen(setup, transformed.get(i)?.position) };
        let w0 = transformed[triangles[0].0].position[3];
        let mut corners = Vec::new();
        for &(a, b, c, _) in triangles.iter() {
            let mut triangle = Vec::new();
            for i in [a, b, c] {
                let v = &transformed[i];
                if (v.position[3] - w0).abs() > 1e-6 * w0.abs().max(1.0) {
                    return no("w differs");
                }
                let Some(p) = corner(i) else { return no("a corner is clipped") };
                triangle.push((p, i));
            }
            // Culled (VLC culls back faces): drawn by the triangles, which
            // leave it out. The rasterizer's test: clockwise on the
            // screen (y down) is the front unless front faces are
            // counter-clockwise.
            if setup.cull != Cull::None {
                let [(p, _), (q, _), (r, _)] = [triangle[0], triangle[1], triangle[2]];
                let area = (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
                let front = (area > 0.0) != setup.front_ccw;
                if (setup.cull == Cull::Front) == front {
                    return no("a triangle is culled");
                }
            }
            corners.push(triangle);
        }
        let xs: Vec<f32> = corners.iter().flatten().map(|((x, _), _)| *x).collect();
        let ys: Vec<f32> = corners.iter().flatten().map(|((_, y), _)| *y).collect();
        let (x0, x1) = (xs.iter().copied().fold(f32::MAX, f32::min), xs.iter().copied().fold(f32::MIN, f32::max));
        let (y0, y1) = (ys.iter().copied().fold(f32::MAX, f32::min), ys.iter().copied().fold(f32::MIN, f32::max));
        if !(x1 > x0 && y1 > y0) {
            return no("empty");
        }
        // Each corner of each triangle is a corner of the rectangle; each
        // triangle has three different ones (half the rectangle), and the
        // two share one diagonal and differ in their third corner.
        let at = |(x, y): (f32, f32)| -> Option<u8> {
            let cx = if x == x0 { 0 } else if x == x1 { 1 } else { return None };
            let cy = if y == y0 { 0 } else if y == y1 { 2 } else { return None };
            Some(cx | cy)
        };
        let mut sets = [0u8; 2];
        for (set, triangle) in sets.iter_mut().zip(&corners) {
            for &(p, _) in triangle {
                let Some(c) = at(p) else { return no("a corner off the rectangle") };
                *set |= 1 << c;
            }
            if set.count_ones() != 3 {
                return no("a triangle short of three corners");
            }
        }
        let shared = sets[0] & sets[1];
        if sets[0] | sets[1] != 0xF || !(shared == 0b1001 || shared == 0b0110) {
            return no("the triangles do not tile it");
        }
        // The values as planes a + b·x + c·y, from the first triangle's
        // corners; the fourth corner must agree (else the two triangles
        // interpolate differently).
        let first: Vec<((f32, f32), usize)> = corners[0].clone();
        let fourth = corners[1].iter().find(|&&(p, _)| at(p).is_some_and(|c| sets[0] & (1 << c) == 0)).copied();
        let Some(fourth) = fourth else { return no("no fourth corner") };
        let ((ax, ay), ia) = first[0];
        let ((bx, by), ib) = first[1];
        let ((cx, cy), ic) = first[2];
        let (ax, ay, bx, by, cx, cy) = (f64::from(ax), f64::from(ay), f64::from(bx), f64::from(by), f64::from(cx), f64::from(cy));
        let det = (bx - ax) * (cy - ay) - (cx - ax) * (by - ay);
        if det == 0.0 {
            return no("degenerate");
        }
        let flat = &setup.flat;
        let plane = |i: usize| -> Option<[f64; 3]> {
            let value = |v: usize| transformed[v].values.get(i).copied().map(f64::from);
            let (va, vb, vc, vd) = (value(ia)?, value(ib)?, value(ic)?, value(fourth.1)?);
            if flat.get(i).copied().unwrap_or(false) && !(va == vb && vb == vc && vc == vd) {
                return None;
            }
            let b = ((vb - va) * (cy - ay) - (vc - va) * (by - ay)) / det;
            let c = ((bx - ax) * (vc - va) - (cx - ax) * (vb - va)) / det;
            let a = va - b * ax - c * ay;
            let ((dx, dy), _) = fourth;
            let expected = a + b * f64::from(dx) + c * f64::from(dy);
            ((expected - vd).abs() <= 1e-4 * (1.0 + vd.abs())).then_some([a, b, c])
        };
        let covered = raster::covered(x0, y0, x1, y1).intersect(&setup.clip);
        if covered.x0 >= covered.x1 || covered.y0 >= covered.y1 {
            return true;
        }
        let filled = program.fill_rect(covered, &plane, &mut target.color, target.width);
        #[cfg(test)]
        RECTS.with(|n| n.set(n.get() + u32::from(filled)));
        if !filled {
            return no("its program or textures");
        }
        no("");
        true
    }

    /// Put the drawn framebuffer and the textures back into `context`
    /// (unless it changed size meanwhile: then the drawing is lost, as on
    /// a resize).
    pub(super) fn finish(self, context: &mut Context) {
        // The context changed size meanwhile: the drawing is lost, and
        // what its buffer holds is not what was named.
        if (context.width, context.height) != self.size || !context.color.is_empty() {
            context.replay.forget();
        }
        self.target.finish(context, self.size);
    }

    /// A hash of all the draw reads but the framebuffer (#542), and its
    /// program, when it is a draw this can name: a program's, writing
    /// colour only (no depth or stencil test, one sample, no fixed-
    /// function texturing or the rest `Extra` takes), of a few vertices.
    pub(super) fn frame_key(&self) -> Option<(u64, std::rc::Rc<super::glsl::Linked>)> {
        let Pass { target, transformed, sizes, setup, points, lines, triangles, size, line_width, point_info, line_info, independent_lines, line_provoking, skip: _ } = self;
        let Target {
            width,
            height,
            // The framebuffer: what `replay` names.
            color: _,
            depth: _,
            texture,
            alpha_test,
            depth_test,
            depth_write,
            blend,
            blend_color,
            program,
            depth_offset,
            extra,
            flat,
            scratch: _,
            samples,
            coverage,
            alpha_to_coverage,
            alpha_to_one,
        } = target;
        if texture.is_some() || depth_test.is_some() || *depth_write || extra.is_some() || samples.is_some() || transformed.len() > 64 {
            return None;
        }
        let program = program.as_ref()?;
        let mut h = super::replay::Fold::new();
        h.debug(&(width, height, alpha_test, blend, blend_color, depth_offset, flat, coverage, alpha_to_coverage, alpha_to_one));
        h.debug(&(transformed, sizes, setup, points, lines, triangles, size, line_width, point_info, line_info, independent_lines, line_provoking));
        let linked = program.frame_key(&mut h, u64::from(*width) * u64::from(*height))?;
        Some((h.finish(), linked))
    }

    /// About how many pixels its triangles cover at most: their box on the
    /// screen, or the whole framebuffer when a corner is clipped (0 for
    /// points and lines). For `slow::start_off_cpu` (#168).
    pub(super) fn pixels(&self) -> u64 {
        if self.skip {
            return 0;
        }
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(a, b, c, _) in &self.triangles {
            for i in [a, b, c] {
                let Some((x, y)) = self.transformed.get(i).and_then(|v| raster::on_screen(&self.setup, v.position)) else {
                    return u64::from(self.size.0) * u64::from(self.size.1);
                };
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
        }
        if x1 < x0 {
            return 0;
        }
        let width = (x1.min(w) - x0.max(0.0)).max(0.0);
        let height = (y1.min(h) - y0.max(0.0)).max(0.0);
        (width * height) as u64
    }
}

impl Context {
    /// The fragments of a pixel rectangle or a bitmap (glDrawPixels,
    /// glCopyPixels, glBitmap; OpenGL 2.1 sections 3.6.4, 3.7 and 4.3.3):
    /// one at each window pixel (x, y from the bottom) with its own depth
    /// and colour (a depth rectangle's: the raster colour; a colour one's:
    /// its pixel's), the raster position's texture coordinates, through
    /// the per-fragment operations a fixed-function draw takes (scissor,
    /// texturing or a bound program's fragment shader, alpha, stencil
    /// and depth tests, blending or the logical operation, the colour mask,
    /// the draw buffers, every sample). The
    /// depth is written only as the depth test writes it: with the test
    /// on and glDepthMask(GL_TRUE).
    pub(super) fn pixel_fragments(&mut self, cells: &[(i32, i32, f32, [f32; 4])], texcoord: [f32; 4]) {
        let size = (self.width, self.height);
        let rect = self.clip_rect();
        let setup = self.setup();
        // A bound program's fragment shader shades them (#357), reading
        // the colour and coordinates where the fixed function has them.
        let program = self.pixel_program();
        let mut target = Target::new(self, program, &setup);
        let mut values: Vec<f32> = [0.0; 4].iter().chain(&texcoord).copied().collect();
        for &(x, y, z, color) in cells {
            let row = size.1 as i32 - 1 - y;
            if x < rect.x0 || x >= rect.x1 || row < rect.y0 || row >= rect.y1 {
                continue;
            }
            values[..4].copy_from_slice(&color);
            let f = raster::Fragment { x, y: row, z, inv_w: 1.0, front: true, values: &values, mask: raster::ALL_SAMPLES, dz: [0.0; 2] };
            target.fragment_at(&f, None);
        }
        target.finish(self, size);
    }
}

/// The per-fragment stage of a draw: texturing, fog, the alpha, stencil
/// and depth tests, blending or a logical operation, and the write into
/// each draw buffer. Works on the framebuffer moved out of the context,
/// so the rasterizer's callback can borrow it.
struct Target {
    width: u32,
    height: u32,
    color: Vec<u32>,
    depth: Vec<f32>,
    /// The fixed function's texture units, None when it textures nothing.
    texture: Option<super::fixed_draw::FixedTexturing>,
    alpha_test: Option<(Compare, f32)>,
    depth_test: Option<Compare>,
    depth_write: bool,
    blend: raster::Blend,
    blend_color: [f32; 4],
    program: Option<Box<FragmentProgram>>,
    depth_offset: f32,
    /// What a plain draw leaves out (`Pass::rect` draws only those
    /// without): stencil, fog, logic op, stipples, draw buffers past the
    /// first, float buffers, queries.
    extra: Option<Box<super::fixed_draw::Extra>>,
    /// Values drawn flat (for a neighbour's values, `raster::Plane`).
    flat: Vec<bool>,
    /// The neighbours' values (scratch).
    scratch: Vec<f32>,
    /// A multisample framebuffer's samples past the first (taken), and
    /// what is done with them: the samples a fragment may write
    /// (`Context::coverage_mask`), GL_SAMPLE_ALPHA_TO_COVERAGE and
    /// GL_SAMPLE_ALPHA_TO_ONE.
    samples: Option<Box<super::framebuffer::SampleBuffers>>,
    coverage: u32,
    alpha_to_coverage: bool,
    alpha_to_one: bool,
}

impl Target {
    fn new(context: &mut Context, mut program: Option<Box<FragmentProgram>>, setup: &Setup) -> Self {
        let texture = if program.is_none() { super::fixed_draw::FixedTexturing::take(context) } else { None };
        if let Some(p) = program.as_mut() {
            p.take_textures(context);
        }
        let mut extra = super::fixed_draw::Extra::take(context, program.is_some());
        if let Some(e) = extra.as_mut() {
            e.triangles = true;
        }
        let multisample = context.raster_samples() > 1;
        let coverage = context.coverage_mask();
        Self {
            samples: context.sample_buffers.take(),
            coverage,
            alpha_to_coverage: multisample && context.is_enabled(GL_SAMPLE_ALPHA_TO_COVERAGE),
            alpha_to_one: multisample && context.is_enabled(GL_SAMPLE_ALPHA_TO_ONE),
            width: context.width,
            height: context.height,
            color: core::mem::take(&mut context.color),
            depth: core::mem::take(&mut context.depth),
            texture,
            alpha_test: context.is_enabled(GL_ALPHA_TEST).then_some((context.alpha_func, context.alpha_ref)),
            depth_test: context.is_enabled(GL_DEPTH_TEST).then_some(context.depth_func),
            depth_write: context.depth_mask && context.is_enabled(GL_DEPTH_TEST),
            blend: context.blend,
            blend_color: context.blend_color,
            program,
            depth_offset: 0.0,
            extra,
            flat: setup.flat.clone(),
            scratch: Vec::new(),
        }
    }

    fn finish(self, context: &mut Context, size: (u32, u32)) {
        let same = (context.width, context.height) == size && context.color.is_empty();
        if same {
            context.color = self.color;
            context.depth = self.depth;
            if self.samples.is_some() {
                context.sample_buffers = self.samples;
            }
        }
        if let Some(extra) = self.extra {
            extra.finish(context, same);
        }
        if let Some(fixed) = self.texture {
            fixed.finish(context);
        }
        if let Some(p) = self.program {
            // A texture (re)made meanwhile by name stays as it is now.
            let mut textures = p.textures;
            for t in textures.values_mut() {
                t.sampler_object = None;
            }
            textures.extend(core::mem::take(&mut context.textures));
            context.textures = textures;
        }
    }

    /// A fragment of a primitive (a triangle's whose values `plane` gives
    /// anywhere; a line's or a point's: None): shaded now, or, with
    /// `pending` (a program that runs quads), admitted and gathered into
    /// its quad, the quads waiting shaded first when it can't join them.
    fn gather(&mut self, pending: &mut Option<raster::quads::Quads>, f: &raster::Fragment, plane: Option<&raster::Plane>) {
        super::profile::add(super::profile::Counter::Fragments, 1);
        let Some(quads) = pending.as_mut() else { return self.fragment_at(f, plane) };
        if !self.admits(f) {
            return;
        }
        super::profile::add(super::profile::Counter::Admitted, 1);
        if !quads.takes(f) {
            self.shade_quads(quads, plane);
        }
        quads.push(f);
    }

    /// Shade the quads `gather` left waiting (the end of a primitive).
    fn flush(&mut self, pending: &mut Option<raster::quads::Quads>, plane: Option<&raster::Plane>) {
        if let Some(quads) = pending.as_mut() {
            self.shade_quads(quads, plane);
        }
    }

    /// A fragment of a triangle whose values `plane` gives anywhere (for
    /// derivatives: mip levels), or of a line or point (None).
    fn fragment_at(&mut self, f: &raster::Fragment, plane: Option<&raster::Plane>) {
        if !self.admits(f) {
            return;
        }
        let shaded = match &mut self.program {
            Some(program) => match program.shade_at(f, plane, &self.flat, &mut self.scratch) {
                Some(shaded) => Some(shaded),
                None => return,
            },
            None => None,
        };
        self.complete(f, shaded, plane);
    }

    /// Whether a fragment is shaded: its pixel is the context's, and, for
    /// a program that leaves depth alone and keeps every fragment, it
    /// passes the depth test (done first, so hidden fragments are not
    /// shaded).
    fn admits(&self, f: &raster::Fragment) -> bool {
        let window_y = self.height as i32 - 1 - f.y;
        if self.extra.as_ref().is_some_and(|extra| !extra.owns(f.x, window_y)) {
            return false;
        }
        // Stencil (and so the depth test's stencil update) needs the
        // whole test after shading.
        let stencil = self.extra.as_ref().is_some_and(|e| e.stencil.is_some());
        if let (Some(program), Some(func)) = (&self.program, self.depth_test) {
            if program.early_depth && !stencil && self.samples.is_none() {
                let at = (f.y as u32 * self.width + f.x as u32) as usize;
                let z = f.z + self.depth_offset;
                return func.test(z.clamp(0.0, 1.0), self.depth[at]);
            }
        }
        true
    }

    /// Shade the quads gathered in `pending` (a triangle's, whose values
    /// `plane` gives anywhere; a line's or a point's, None: no helpers)
    /// and put each fragment kept through the rest of the stage; `pending`
    /// is emptied.
    fn shade_quads(&mut self, pending: &mut raster::quads::Quads, plane: Option<&raster::Plane>) {
        use super::profile::{add, Counter, Timer};
        add(Counter::Quads, pending.quads.len() as u64);
        for k in 0..pending.quads.len() {
            let lanes = pending.quads[k].1;
            let Some(program) = self.program.as_mut() else { break };
            let timer = Timer::start(Counter::ShadeUs);
            let kept = program.shade_quad(pending, lanes, plane, &self.flat, &mut self.scratch);
            drop(timer);
            let _timer = Timer::start(Counter::MergeUs);
            add(Counter::PixelLanes, lanes.iter().filter(|&&i| i != u32::MAX).count() as u64);
            add(Counter::Merged, u64::from(kept.count_ones()));
            for (l, &index) in lanes.iter().enumerate() {
                if kept & (1 << l) != 0 {
                    let shaded = self.program.as_mut().map(|p| p.lane(l));
                    self.complete(&pending.whole(index), shaded, plane);
                }
            }
        }
        pending.clear();
    }

    /// The rest of the stage for a fragment admitted (`admits`) and
    /// shaded (`shaded`: the program's colour and depth; None: no
    /// program): texturing (by `plane`'s derivatives), fog, the alpha
    /// test, and the merge.
    fn complete(&mut self, f: &raster::Fragment, shaded: Option<([f32; 4], Option<f32>)>, plane: Option<&raster::Plane>) {
        let at = (f.y as u32 * self.width + f.x as u32) as usize;
        let value = |i: usize| f.values.get(i).copied().unwrap_or(1.0);
        let mut color = [value(0), value(1), value(2), value(3)];
        let mut raw = color;
        let mut z = f.z + self.depth_offset;
        if let Some((shaded, depth)) = shaded {
            raw = shaded;
            color = shaded.map(|c| c.clamp(0.0, 1.0));
            if let Some(d) = depth {
                z = d;
            }
        }
        if let Some(fixed) = &self.texture {
            color = fixed.apply(color, f, plane, &self.flat, &mut self.scratch);
            raw = color;
        }
        if let Some(fog) = self.extra.as_ref().and_then(|e| e.fog.as_ref()) {
            color = fog.apply(color, f.values.get(super::fixed_draw::FOG_VALUE).copied().unwrap_or(0.0));
            raw = color;
        }
        if let Some((func, reference)) = self.alpha_test {
            if !func.test(color[3], reference) {
                return;
            }
        }
        if self.samples.is_none() {
            self.merge(at, z, color, raw, f.front);
        } else {
            self.merge_samples(f, at, z, color, raw);
        }
    }

    /// Multisampling: the samples the fragment covers and may write,
    /// each depth-tested at its own depth and written into its own
    /// buffer (sample 0 the context's). Out of line, so that the
    /// single-sample path stays as it was (#199).
    #[inline(never)]
    fn merge_samples(&mut self, f: &raster::Fragment, at: usize, z: f32, mut color: [f32; 4], mut raw: [f32; 4]) {
        let Some(mut samples) = self.samples.take() else { return };
        let count = samples.count;
        let mut mask = f.mask & self.coverage & samples_mask(count);
        if self.alpha_to_coverage {
            mask &= samples_mask((color[3].clamp(0.0, 1.0) * count as f32).round() as u32);
        }
        if self.alpha_to_one {
            color[3] = 1.0;
            raw[3] = 1.0;
        }
        let positions = raster::sample_positions(count);
        for k in 0..count as usize {
            if mask & (1 << k) == 0 {
                continue;
            }
            let (ox, oy) = positions.get(k).copied().unwrap_or((0.5, 0.5));
            let zk = z + f.dz[0] * (ox - 0.5) + f.dz[1] * (oy - 0.5);
            if k == 0 {
                self.merge(at, zk, color, raw, f.front);
            } else if let Some(plane) = samples.planes.get_mut(k - 1) {
                self.swap_sample(plane);
                self.merge(at, zk, color, raw, f.front);
                self.swap_sample(plane);
            }
        }
        self.samples = Some(samples);
    }

    /// Trade the buffers a draw writes (colour, depth, and those `extra`
    /// took: stencil, attachment 0's floats, the draw buffers past the
    /// first) with a sample's; a second call trades them back.
    fn swap_sample(&mut self, plane: &mut super::framebuffer::SamplePlane) {
        core::mem::swap(&mut self.color, &mut plane.color);
        core::mem::swap(&mut self.depth, &mut plane.depth);
        if let Some(extra) = self.extra.as_mut() {
            if let Some((stencil, _)) = extra.stencil.as_mut() {
                core::mem::swap(stencil, &mut plane.stencil);
            }
            if extra.color_floats.is_some() {
                core::mem::swap(&mut extra.color_floats, &mut plane.floats);
            }
            if !extra.buffers.is_empty() {
                core::mem::swap(&mut extra.buffers, &mut plane.extra);
            }
        }
    }

    /// The tests and the write of a fragment at `at` (window depth `z`)
    /// into the buffers there are (a multisample fragment's sample's,
    /// swapped in): the stencil test, the depth test, blending or a
    /// logical operation into each draw buffer.
    #[inline(always)]
    fn merge(&mut self, at: usize, z: f32, color: [f32; 4], raw: [f32; 4], front: bool) {
        if let Some(extra) = self.extra.as_mut() {
            if let Some((buffer, state)) = &mut extra.stencil {
                let stored = buffer.get(at).copied().unwrap_or(0);
                if !state.test(front, stored) {
                    if let Some(s) = buffer.get_mut(at) {
                        *s = state.update(front, 0, stored);
                    }
                    return;
                }
                let depth_passed = self.depth_test.is_none_or(|func| func.test(z.clamp(0.0, 1.0), self.depth[at]));
                if let Some(s) = buffer.get_mut(at) {
                    *s = state.update(front, if depth_passed { 2 } else { 1 }, stored);
                }
            }
        }
        if let Some(func) = self.depth_test {
            let z = z.clamp(0.0, 1.0);
            if !func.test(z, self.depth[at]) {
                return;
            }
            if self.depth_write {
                self.depth[at] = z;
            }
        }
        match &mut self.extra {
            Some(extra) => {
                extra.samples += 1;
                let program = self.program.as_deref();
                extra.write(at, &mut self.color, color, raw, program, &self.blend, self.blend_color);
            }
            None => {
                let dst = raster::unpack_argb(self.color[at]);
                let out = self.blend.apply(color, dst, self.blend_color);
                self.color[at] = raster::pack_argb(out);
            }
        }
    }
}
