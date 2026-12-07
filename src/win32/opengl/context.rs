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
    objects::{Objects, VertexArray, MAX_ATTRIBS},
    shading::FragmentProgram,
};
use crate::win32::raster::{
    self,
    texture::{sample_2d, Address, Sampler},
    BlendOp, Compare, Convention, Cull, Factor, Setup, Vertex, Viewport,
};

pub const GL_NO_ERROR: u32 = 0;
pub const GL_INVALID_ENUM: u32 = 0x0500;
pub const GL_INVALID_VALUE: u32 = 0x0501;
pub const GL_INVALID_OPERATION: u32 = 0x0502;
pub const GL_STACK_OVERFLOW: u32 = 0x0503;
pub const GL_STACK_UNDERFLOW: u32 = 0x0504;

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

pub const GL_FRONT: u32 = 0x0404;
pub const GL_BACK: u32 = 0x0405;
pub const GL_FRONT_AND_BACK: u32 = 0x0408;
pub const GL_CW: u32 = 0x0900;
pub const GL_CCW: u32 = 0x0901;
pub const GL_FLAT: u32 = 0x1D00;
pub const GL_LINE: u32 = 0x1B01;
pub const GL_FILL: u32 = 0x1B02;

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
pub const GL_LIGHT_MODEL_AMBIENT: u32 = 0x0B53;
pub const GL_LIGHT_MODEL_TWO_SIDE: u32 = 0x0B52;

/// A vertex as the program gave it: object position and the current
/// colour, texture coordinates and normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlVertex {
    pub position: [f32; 4],
    pub color: [f32; 4],
    pub texcoord: [f32; 4],
    pub normal: [f32; 3],
}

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
    DeleteTextures(Vec<u32>),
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
}

#[derive(Clone, Copy, Debug)]
pub struct Material {
    pub ambient: [f32; 4],
    pub diffuse: [f32; 4],
    pub specular: [f32; 4],
    pub emission: [f32; 4],
    pub shininess: f32,
}

impl Default for Material {
    fn default() -> Self {
        Self {
            ambient: [0.2, 0.2, 0.2, 1.0],
            diffuse: [0.8, 0.8, 0.8, 1.0],
            specular: [0.0, 0.0, 0.0, 1.0],
            emission: [0.0, 0.0, 0.0, 1.0],
            shininess: 0.0,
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

pub fn transform(m: &Matrix, v: [f32; 4]) -> [f32; 4] {
    let mut out = [0.0; 4];
    for (row, slot) in out.iter_mut().enumerate() {
        *slot = m[row] * v[0] + m[4 + row] * v[1] + m[8 + row] * v[2] + m[12 + row] * v[3];
    }
    out
}

/// The inverse of the upper 3x3 part, transposed (for normals).
fn normal_matrix(m: &Matrix) -> [[f32; 3]; 3] {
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

fn normalize3(v: [f32; 3]) -> [f32; 3] {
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
    pub bound_texture: u32,
    pub tex_env_mode: u32,
    pub tex_env_color: [f32; 4],
    pub lights: [Light; 8],
    pub material: Material,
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
            current: GlVertex { position: [0.0, 0.0, 0.0, 1.0], color: [1.0; 4], texcoord: [0.0, 0.0, 0.0, 1.0], normal: [0.0, 0.0, 1.0] },
            primitive: None,
            pending: Vec::new(),
            textures: HashMap::new(),
            bound_texture: 0,
            tex_env_mode: GL_MODULATE,
            tex_env_color: [0.0; 4],
            lights,
            material: Material::default(),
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
        let mut color = vec![0u32; (width * height) as usize];
        let mut depth = vec![1.0f32; (width * height) as usize];
        // Keep what overlaps, bottom-aligned (OpenGL's origin).
        for y in 0..height.min(self.height) {
            for x in 0..width.min(self.width) {
                let from = ((self.height - 1 - y) * self.width + x) as usize;
                let to = ((height - 1 - y) * width + x) as usize;
                color[to] = self.color[from];
                depth[to] = self.depth[from];
            }
        }
        self.width = width;
        self.height = height;
        self.color = color;
        self.depth = depth;
        if !self.viewport_set {
            self.viewport = [0, 0, width as i32, height as i32];
            self.scissor = [0, 0, width as i32, height as i32];
        }
    }

    pub fn is_enabled(&self, cap: u32) -> bool {
        self.enabled.get(&cap).copied().unwrap_or(false)
    }

    fn set_error(&mut self, error: u32) {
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

    fn execute(&mut self, cmd: Cmd) {
        // Between glBegin and glEnd only vertex data is allowed.
        if self.primitive.is_some()
            && !matches!(cmd, Cmd::Vertex(_) | Cmd::Color(_) | Cmd::TexCoord(_) | Cmd::Normal(_) | Cmd::End | Cmd::Material(..) | Cmd::CallList(_) | Cmd::Nop)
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
            Cmd::Clear(mask) => self.clear(mask),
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
                self.active_texture = unit;
                self.bound_texture = self.units[unit as usize];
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
                    self.textures.entry(name).or_default();
                }
            }
            Cmd::TexParameter(pname, value) => {
                let texture = self.textures.entry(self.bound_texture).or_default();
                let v = value[0] as u32;
                match pname {
                    GL_TEXTURE_MIN_FILTER => texture.min_filter = v,
                    GL_TEXTURE_MAG_FILTER => texture.mag_filter = v,
                    GL_TEXTURE_WRAP_S => texture.wrap_s = v,
                    GL_TEXTURE_WRAP_T => texture.wrap_t = v,
                    GL_TEXTURE_BORDER_COLOR => texture.border = value,
                    0x884D => texture.compare_func = v, // GL_TEXTURE_COMPARE_FUNC
                    _ => {}
                }
            }
            Cmd::TexEnv(pname, value) => match pname {
                GL_TEXTURE_ENV_MODE => self.tex_env_mode = value[0] as u32,
                GL_TEXTURE_ENV_COLOR => self.tex_env_color = value,
                _ => {}
            },
            Cmd::TexImage(level, width, height, texels) => {
                let texture = self.textures.entry(self.bound_texture).or_default();
                if level == 0 {
                    texture.width = width;
                    texture.height = height;
                    texture.texels = texels;
                    texture.depth = None;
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
                for row in 0..height {
                    for column in 0..width {
                        let at = ((y as u32 + row) * tw + x as u32 + column) as usize;
                        target[at] = texels[(row * width + column) as usize];
                    }
                }
            }
            Cmd::DeleteTextures(names) => {
                for name in names {
                    self.textures.remove(&name);
                    if self.bound_texture == name {
                        self.bound_texture = 0;
                    }
                    for unit in self.units.iter_mut().filter(|u| **u == name) {
                        *unit = 0;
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
                    GL_CONSTANT_ATTENUATION => l.attenuation[0] = value[0],
                    GL_LINEAR_ATTENUATION => l.attenuation[1] = value[0],
                    GL_QUADRATIC_ATTENUATION => l.attenuation[2] = value[0],
                    _ => {}
                }
            }
            Cmd::Material(_face, pname, value) => match pname {
                GL_AMBIENT => self.material.ambient = value,
                GL_DIFFUSE => self.material.diffuse = value,
                GL_SPECULAR => self.material.specular = value,
                GL_EMISSION => self.material.emission = value,
                GL_SHININESS => self.material.shininess = value[0],
                GL_AMBIENT_AND_DIFFUSE => {
                    self.material.ambient = value;
                    self.material.diffuse = value;
                }
                _ => {}
            },
            Cmd::LightModel(pname, value) => {
                if pname == GL_LIGHT_MODEL_AMBIENT {
                    self.light_model_ambient = value;
                }
            }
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
            Cmd::Draw(mode, vertices) => self.draw(mode, &vertices),
            Cmd::Nop => {}
        }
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
    fn clip_rect(&self) -> raster::Rect {
        let all = raster::Rect::new(0, 0, self.width as i32, self.height as i32);
        if !self.is_enabled(GL_SCISSOR_TEST) {
            return all;
        }
        let [x, y, w, h] = self.scissor;
        let top = self.height as i32 - (y + h);
        all.intersect(&raster::Rect::new(x, top, x + w, top + h))
    }

    fn clear(&mut self, mask: u32) {
        let rect = self.clip_rect();
        let color = raster::pack_argb(self.clear_color);
        let write = self.blend.write_mask;
        for y in rect.y0..rect.y1 {
            for x in rect.x0..rect.x1 {
                let at = (y as u32 * self.width + x as u32) as usize;
                if mask & GL_COLOR_BUFFER_BIT != 0 {
                    if write == 0xF {
                        self.color[at] = color;
                    } else {
                        let old = raster::unpack_argb(self.color[at]);
                        let mut new = self.clear_color;
                        for (c, value) in new.iter_mut().enumerate() {
                            if write & (1 << c) == 0 {
                                *value = old[c];
                            }
                        }
                        self.color[at] = raster::pack_argb(new);
                    }
                }
                if mask & GL_DEPTH_BUFFER_BIT != 0 && self.depth_mask {
                    self.depth[at] = self.clear_depth;
                }
            }
        }
    }

    /// The colour lighting gives a vertex (eye-space position and normal).
    fn light(&self, eye: [f32; 4], normal: [f32; 3], color: [f32; 4]) -> [f32; 4] {
        let m = &self.material;
        let (ambient_m, diffuse_m) = if self.is_enabled(GL_COLOR_MATERIAL) {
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
    /// (colour, texture coordinates).
    fn transform_vertex(&self, v: &GlVertex) -> Vertex {
        let modelview = self.modelview.last().unwrap_or(&IDENTITY);
        let projection = self.projection.last().unwrap_or(&IDENTITY);
        let eye = transform(modelview, v.position);
        let clip = transform(projection, eye);
        let color = if self.is_enabled(GL_LIGHTING) {
            let n = normal_matrix(modelview);
            let mut normal = [0.0; 3];
            for (row, slot) in normal.iter_mut().enumerate() {
                *slot = n[row][0] * v.normal[0] + n[row][1] * v.normal[1] + n[row][2] * v.normal[2];
            }
            self.light(eye, normalize3(normal), v.color)
        } else {
            v.color.map(|c| c.clamp(0.0, 1.0))
        };
        let texcoord = transform(self.texture_matrix.last().unwrap_or(&IDENTITY), v.texcoord);
        let mut values = Vec::with_capacity(8);
        values.extend_from_slice(&color);
        values.extend_from_slice(&texcoord);
        Vertex::new(clip, values)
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
        setup.wireframe = self.polygon_mode[0] == GL_LINE;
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
        let transformed: Vec<Vertex> = vertices.iter().map(|v| self.transform_vertex(v)).collect();
        let setup = self.setup();
        let sizes = vec![self.point_size; transformed.len()];
        self.rasterize_with(mode, transformed, sizes, setup, None);
    }

    /// Assemble `mode`'s primitives from transformed vertices and draw
    /// them, shading fragments with `program` (else the fixed function).
    pub(super) fn rasterize_with(&mut self, mode: u32, transformed: Vec<Vertex>, sizes: Vec<f32>, setup: Setup, program: Option<Box<FragmentProgram>>) {
        if let Some(mut pass) = self.begin_pass(mode, transformed, sizes, setup, program) {
            pass.run();
            pass.finish(self);
        }
    }

    /// Take a draw out of the context (its framebuffer and textures go
    /// with it): `Pass::run` draws it without the context, so without the
    /// process's lock (#161); `Pass::finish` puts the result back. None
    /// for a mode that is not one (GL_INVALID_ENUM).
    pub(super) fn begin_pass(&mut self, mode: u32, transformed: Vec<Vertex>, sizes: Vec<f32>, setup: Setup, program: Option<Box<FragmentProgram>>) -> Option<Pass> {
        let n = transformed.len();
        // Triangles as (a, b, c, provoking).
        let mut triangles: Vec<(usize, usize, usize, usize)> = Vec::new();
        let mut lines: Vec<(usize, usize)> = Vec::new();
        let mut points = false;
        match mode {
            GL_POINTS => points = true,
            GL_LINES => lines.extend((0..n / 2).map(|i| (2 * i, 2 * i + 1))),
            GL_LINE_STRIP => lines.extend((1..n).map(|i| (i - 1, i))),
            GL_LINE_LOOP => {
                lines.extend((1..n).map(|i| (i - 1, i)));
                if n > 1 {
                    lines.push((n - 1, 0));
                }
            }
            GL_TRIANGLES => triangles.extend((0..n / 3).map(|i| (3 * i, 3 * i + 1, 3 * i + 2, 3 * i + 2))),
            GL_TRIANGLE_STRIP => {
                for i in 2..n {
                    // Every other triangle swapped to keep the winding.
                    if i % 2 == 0 {
                        triangles.push((i - 2, i - 1, i, i));
                    } else {
                        triangles.push((i - 1, i - 2, i, i));
                    }
                }
            }
            GL_TRIANGLE_FAN => triangles.extend((2..n).map(|i| (0, i - 1, i, i))),
            GL_QUADS => {
                for q in 0..n / 4 {
                    let b = q * 4;
                    triangles.push((b, b + 1, b + 2, b + 3));
                    triangles.push((b, b + 2, b + 3, b + 3));
                }
            }
            GL_QUAD_STRIP => {
                for q in 0..(n.saturating_sub(2)) / 2 {
                    let b = q * 2;
                    triangles.push((b, b + 1, b + 3, b + 3));
                    triangles.push((b, b + 3, b + 2, b + 3));
                }
            }
            GL_POLYGON => triangles.extend((2..n).map(|i| (0, i - 1, i, 0))),
            _ => {
                self.set_error(GL_INVALID_ENUM);
                return None;
            }
        }
        // glPolygonOffset's units (GL_POLYGON_OFFSET_FILL): steps of a
        // 24-bit depth buffer; the slope factor is left out.
        let polygon_offset = if self.is_enabled(0x8037) { self.polygon_offset.1 / 16_777_216.0 } else { 0.0 };
        Some(Pass {
            target: Target::new(self, program),
            transformed,
            sizes,
            setup,
            points,
            lines,
            triangles,
            size: (self.width, self.height),
            line_width: self.line_width,
            polygon_offset,
        })
    }

    /// The colour at (x, y) from the bottom-left, for glReadPixels.
    pub fn read(&self, x: i32, y: i32) -> Option<[f32; 4]> {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return None;
        }
        let row = self.height as i32 - 1 - y;
        Some(raster::unpack_argb(self.color[(row as u32 * self.width + x as u32) as usize]))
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
    points: bool,
    lines: Vec<(usize, usize)>,
    triangles: Vec<(usize, usize, usize, usize)>,
    /// The context's size when the pass began.
    size: (u32, u32),
    line_width: f32,
    /// The depth offset of filled triangles (GL_POLYGON_OFFSET_FILL).
    polygon_offset: f32,
}

impl Pass {
    /// Draw it.
    pub(super) fn run(&mut self) {
        if self.rect() {
            return;
        }
        let Pass { target, transformed, sizes, setup, points, lines, triangles, size, line_width, polygon_offset } = self;
        if *points {
            for (i, v) in transformed.iter().enumerate() {
                let size = sizes.get(i).copied().unwrap_or(1.0);
                raster::point(setup, v, size, &mut |f| target.fragment(f));
            }
            return;
        }
        let wide = line_width.round().max(1.0) as i32;
        for &(a, b) in lines.iter() {
            // A wider line: the line again, moved across its direction.
            let (pa, pb) = (&transformed[a], &transformed[b]);
            let w = |p: &Vertex| if p.position[3].abs() > 1e-6 { p.position[3] } else { 1.0 };
            let dx = (pb.position[0] / w(pb) - pa.position[0] / w(pa)) * size.0 as f32;
            let dy = (pb.position[1] / w(pb) - pa.position[1] / w(pa)) * size.1 as f32;
            let along_x = dx.abs() >= dy.abs();
            for k in 0..wide {
                let shift = k - (wide - 1) / 2;
                if shift == 0 {
                    raster::line(setup, pa, pb, 1, &mut |f| target.fragment(f));
                    continue;
                }
                let mut s = setup.clone();
                if along_x {
                    s.viewport.y += shift as f32;
                } else {
                    s.viewport.x += shift as f32;
                }
                raster::line(&s, pa, pb, 1, &mut |f| target.fragment(f));
            }
        }
        target.depth_offset = *polygon_offset;
        for &(a, b, c, provoking) in triangles.iter() {
            let index = [a, b, c].iter().position(|&i| i == provoking).unwrap_or(2);
            raster::triangle(setup, [&transformed[a], &transformed[b], &transformed[c]], index, &mut |f| target.fragment(f));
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
        if *points || !lines.is_empty() || triangles.len() != 2 || setup.cull == Cull::Both || setup.wireframe {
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
        self.target.finish(context, self.size);
    }
}

/// The per-fragment stage of a draw: texturing, the alpha test, the
/// depth test, blending and the write. Works on the framebuffer moved out
/// of the context, so the rasterizer's callback can borrow it.
struct Target {
    width: u32,
    color: Vec<u32>,
    depth: Vec<f32>,
    texture: Option<Texture>,
    sampler: Sampler,
    env_mode: u32,
    env_color: [f32; 4],
    alpha_test: Option<(Compare, f32)>,
    depth_test: Option<Compare>,
    depth_write: bool,
    blend: raster::Blend,
    blend_color: [f32; 4],
    program: Option<Box<FragmentProgram>>,
    depth_offset: f32,
}

impl Target {
    fn new(context: &mut Context, mut program: Option<Box<FragmentProgram>>) -> Self {
        let unit0 = context.texture_units()[0];
        let texture = if context.is_enabled(GL_TEXTURE_2D) && program.is_none() {
            context.textures.get(&unit0).filter(|t| t.width > 0 && t.height > 0).cloned()
        } else {
            None
        };
        if let Some(p) = program.as_mut() {
            p.textures = core::mem::take(&mut context.textures);
        }
        let sampler = texture
            .as_ref()
            .map(|t| Sampler {
                // Minification without mipmaps samples the base level, by
                // the filter's own base: LINEAR and *_MIPMAP_* of LINEAR.
                linear: t.mag_filter == GL_LINEAR,
                address_u: Address::from_gl(t.wrap_s),
                address_v: Address::from_gl(t.wrap_t),
                border: t.border,
            })
            .unwrap_or_default();
        Self {
            width: context.width,
            color: core::mem::take(&mut context.color),
            depth: core::mem::take(&mut context.depth),
            texture,
            sampler,
            env_mode: context.tex_env_mode,
            env_color: context.tex_env_color,
            alpha_test: context.is_enabled(GL_ALPHA_TEST).then_some((context.alpha_func, context.alpha_ref)),
            depth_test: context.is_enabled(GL_DEPTH_TEST).then_some(context.depth_func),
            depth_write: context.depth_mask && context.is_enabled(GL_DEPTH_TEST),
            blend: context.blend,
            blend_color: context.blend_color,
            program,
            depth_offset: 0.0,
        }
    }

    fn finish(self, context: &mut Context, size: (u32, u32)) {
        if (context.width, context.height) == size && context.color.is_empty() {
            context.color = self.color;
            context.depth = self.depth;
        }
        if let Some(p) = self.program {
            // A texture (re)made meanwhile by name stays as it is now.
            let mut textures = p.textures;
            textures.extend(core::mem::take(&mut context.textures));
            context.textures = textures;
        }
    }

    fn fragment(&mut self, f: &raster::Fragment) {
        let at = (f.y as u32 * self.width + f.x as u32) as usize;
        let value = |i: usize| f.values.get(i).copied().unwrap_or(1.0);
        let mut color = [value(0), value(1), value(2), value(3)];
        let mut z = f.z + self.depth_offset;
        if let Some(program) = &mut self.program {
            // A shader that leaves depth alone and keeps every fragment is
            // depth-tested first, so hidden fragments are not shaded.
            if program.early_depth {
                if let Some(func) = self.depth_test {
                    if !func.test(z.clamp(0.0, 1.0), self.depth[at]) {
                        return;
                    }
                }
            }
            let Some((shaded, depth)) = program.shade(f) else { return };
            color = shaded.map(|c| c.clamp(0.0, 1.0));
            if let Some(d) = depth {
                z = d;
            }
        }
        if let Some(texture) = &self.texture {
            let q = if f.values[7] != 0.0 { f.values[7] } else { 1.0 };
            let (s, t) = (f.values[4] / q, f.values[5] / q);
            // Rows are stored bottom first: t = 0 is the first row.
            let fetch = |x: i32, y: i32| raster::unpack_argb(texture.texels[(y as u32 * texture.width + x as u32) as usize]);
            let texel = sample_2d(&self.sampler, texture.width as i32, texture.height as i32, s, t, &fetch);
            color = match self.env_mode {
                GL_REPLACE => texel,
                GL_DECAL => {
                    let a = texel[3];
                    [color[0] * (1.0 - a) + texel[0] * a, color[1] * (1.0 - a) + texel[1] * a, color[2] * (1.0 - a) + texel[2] * a, color[3]]
                }
                GL_ADD => [
                    (color[0] + texel[0]).min(1.0),
                    (color[1] + texel[1]).min(1.0),
                    (color[2] + texel[2]).min(1.0),
                    color[3] * texel[3],
                ],
                GL_BLEND_ENV => {
                    let e = self.env_color;
                    [
                        color[0] * (1.0 - texel[0]) + e[0] * texel[0],
                        color[1] * (1.0 - texel[1]) + e[1] * texel[1],
                        color[2] * (1.0 - texel[2]) + e[2] * texel[2],
                        color[3] * texel[3],
                    ]
                }
                _ => [color[0] * texel[0], color[1] * texel[1], color[2] * texel[2], color[3] * texel[3]],
            };
        }
        if let Some((func, reference)) = self.alpha_test {
            if !func.test(color[3], reference) {
                return;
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
        let dst = raster::unpack_argb(self.color[at]);
        let out = self.blend.apply(color, dst, self.blend_color);
        self.color[at] = raster::pack_argb(out);
    }
}
