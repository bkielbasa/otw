//! Drawing with a GLSL program: the vertex shader run per vertex, the
//! fragment shader per fragment, both on the shader interpreter of
//! `d3d11::dxbc` over registers the program's uniforms, OpenGL's own
//! uniforms (the matrices, lights and material of the fixed function) and
//! uniform buffers fill, sampling the textures bound to the units its
//! samplers name. A program without a vertex (or fragment) shader has the
//! fixed function do that stage.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{collections::HashMap, rc::Rc};

use super::{
    context::{Pass, *},
    glsl::{Linked, StageCode, Type},
    objects::MAX_ATTRIBS,
};
use crate::win32::{
    d3d11::dxbc::{self, affine::Affine, Bindings, Invocation, Lod},
    raster::{
        self,
        texture::{sample_2d, Address, Sampler},
        Vertex,
    },
};

/// A vertex as a program reads it: the fixed-function attributes
/// (gl_Vertex, gl_Color...) and the generic ones by location (raw bits).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadedVertex {
    pub fixed: GlVertex,
    pub generic: [[u32; 4]; MAX_ATTRIBS],
    pub id: u32,
    pub instance: u32,
}

/// What fills a fragment shader input register.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    /// Interpolated values from this index.
    Values(usize),
    FragCoord,
    FrontFacing,
    PointCoord,
    Zero,
}

/// What fills a vertex shader input register.
#[derive(Clone, Copy, Debug, PartialEq)]
enum VertexSource {
    Position,
    Color,
    Normal,
    TexCoord(usize),
    Generic(usize),
    VertexId,
    InstanceId,
    Zero,
}

/// The fragment stage of a draw with a program.
pub(super) struct FragmentProgram {
    linked: Rc<Linked>,
    invocation: Invocation,
    inputs: Vec<(usize, Source)>,
    constants: Vec<[u32; 4]>,
    sampler_units: Vec<u32>,
    units: [u32; 16],
    pub(super) textures: HashMap<u32, Texture>,
    height: u32,
    pub(super) early_depth: bool,
    /// The program as affine forms, when it is one (`dxbc::affine`).
    affine: Option<Affine>,
    scratch: Vec<f32>,
}

/// Whether simple programs take the affine path (OTW_GL_INTERPRET=1:
/// every program through the interpreter, to compare).
fn fast_path() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    !*OFF.get_or_init(|| std::env::var_os("OTW_GL_INTERPRET").is_some_and(|v| v != "0"))
}

/// The value of a fragment shader input register's component.
#[inline]
fn input_value(source: Source, f: &raster::Fragment, height: u32, c: usize) -> u32 {
    match source {
        Source::Values(at) => f.values.get(at + c).copied().unwrap_or(0.0).to_bits(),
        Source::FragCoord => [f.x as f32 + 0.5, height as f32 - f.y as f32 - 0.5, f.z, f.inv_w][c].to_bits(),
        Source::FrontFacing => {
            if f.front {
                u32::MAX
            } else {
                0
            }
        }
        Source::PointCoord => [0.5f32.to_bits(), 0.5f32.to_bits(), 0, 0][c],
        Source::Zero => 0,
    }
}

/// The textures and uniforms a running shader reads.
struct Bound<'a> {
    constants: &'a [[u32; 4]],
    textures: &'a HashMap<u32, Texture>,
    units: &'a [u32; 16],
    sampler_units: &'a [u32],
}

impl Bound<'_> {
    fn texture(&self, slot: u32) -> Option<&Texture> {
        let unit = *self.sampler_units.get(slot as usize)?;
        let name = *self.units.get(unit as usize)?;
        self.textures.get(&name).filter(|t| t.width > 0 && t.height > 0)
    }
}

impl Bindings for Bound<'_> {
    fn constant(&self, _slot: u32, index: u32) -> [u32; 4] {
        self.constants.get(index as usize).copied().unwrap_or([0; 4])
    }

    fn sample(&self, texture: u32, _sampler: u32, coord: [f32; 4], lod: Lod, compare: Option<f32>, _offset: [i32; 3]) -> [f32; 4] {
        let Some(t) = self.texture(texture) else { return [0.0, 0.0, 0.0, 1.0] };
        // An explicit level (textureLod); implicit ones take level 0 for
        // now (mip selection from derivatives: #155).
        let level = match lod {
            Lod::Level(l) => l.round().max(0.0) as usize,
            Lod::Gradient { .. } => 0,
        };
        let sampler = t.sampler();
        if let Some(depth) = &t.depth {
            let (w, h) = (t.width as i32, t.height as i32);
            let fetch = |x: i32, y: i32| {
                let d = depth[(y as u32 * t.width + x as u32) as usize];
                [d, d, d, 1.0]
            };
            let d = sample_2d(&sampler, w, h, coord[0], coord[1], &fetch)[0];
            return match compare {
                Some(reference) => {
                    let pass = raster::Compare::from_index(t.compare_func.wrapping_sub(0x200)).test(reference.clamp(0.0, 1.0), d);
                    [if pass { 1.0 } else { 0.0 }; 4]
                }
                None => [d, d, d, 1.0],
            };
        }
        let (w, h, texels) = t.level(level);
        let fetch = |x: i32, y: i32| raster::unpack_argb(texels[(y as u32 * w + x as u32) as usize]);
        sample_2d(&sampler, w as i32, h as i32, coord[0], coord[1], &fetch)
    }

    fn load(&self, texture: u32, coord: [i32; 4], _offset: [i32; 3]) -> [u32; 4] {
        let Some(t) = self.texture(texture) else { return [0; 4] };
        let (w, h, texels) = t.level(coord[3].max(0) as usize);
        let (x, y) = (coord[0], coord[1]);
        if x < 0 || y < 0 || x as u32 >= w || y as u32 >= h {
            return [0; 4];
        }
        if let (Some(depth), 0) = (&t.depth, coord[3]) {
            let d = depth[(y as u32 * w + x as u32) as usize].to_bits();
            return [d, d, d, 1.0f32.to_bits()];
        }
        raster::unpack_argb(texels[(y as u32 * w + x as u32) as usize]).map(f32::to_bits)
    }

    fn resinfo(&self, texture: u32, mip: u32) -> [f32; 4] {
        let Some(t) = self.texture(texture) else { return [0.0; 4] };
        let (w, h, _) = t.level(mip as usize);
        [w as f32, h as f32, 1.0, (1 + t.levels.len()) as f32]
    }
}

impl Texture {
    /// A mip level's size and texels (the nearest one there is).
    pub fn level(&self, level: usize) -> (u32, u32, &[u32]) {
        if level == 0 || self.levels.is_empty() {
            return (self.width, self.height, &self.texels);
        }
        let (w, h, texels) = &self.levels[(level - 1).min(self.levels.len() - 1)];
        (*w, *h, texels)
    }

    pub fn sampler(&self) -> Sampler {
        Sampler {
            linear: self.mag_filter == GL_LINEAR,
            address_u: Address::from_gl(self.wrap_s),
            address_v: Address::from_gl(self.wrap_t),
            border: self.border,
        }
    }
}

fn floats(r: [u32; 4]) -> [f32; 4] {
    r.map(f32::from_bits)
}

/// A matrix's 4x4 inverse (identity when it has none).
pub fn invert(m: &Matrix) -> Matrix {
    let a = |r: usize, c: usize| f64::from(m[c * 4 + r]);
    let mut inv = [0.0f64; 16];
    // Cofactors by 3x3 determinants.
    let mut det = 0.0;
    for r in 0..4 {
        for c in 0..4 {
            let rows: Vec<usize> = (0..4).filter(|x| *x != r).collect();
            let cols: Vec<usize> = (0..4).filter(|x| *x != c).collect();
            let e = |i: usize, j: usize| a(rows[i], cols[j]);
            let minor = e(0, 0) * (e(1, 1) * e(2, 2) - e(1, 2) * e(2, 1)) - e(0, 1) * (e(1, 0) * e(2, 2) - e(1, 2) * e(2, 0))
                + e(0, 2) * (e(1, 0) * e(2, 1) - e(1, 1) * e(2, 0));
            let cof = if (r + c) % 2 == 0 { minor } else { -minor };
            // inverse(c, r) = cof(r, c) / det: column-major index r * 4 + c.
            inv[r * 4 + c] = cof;
            if r == 0 {
                det += a(0, c) * cof;
            }
        }
    }
    if det.abs() < 1e-30 {
        return IDENTITY;
    }
    core::array::from_fn(|i| (inv[i] / det) as f32)
}

pub fn transpose(m: &Matrix) -> Matrix {
    core::array::from_fn(|i| m[(i % 4) * 4 + i / 4])
}

fn columns(m: &Matrix, n: usize) -> Vec<[f32; 4]> {
    (0..n).map(|c| core::array::from_fn(|r| if r < n { m[c * 4 + r] } else { 0.0 })).collect()
}

impl Context {
    /// Whether draws go through a linked program.
    pub fn program_active(&self) -> bool {
        self.program != 0 && self.objects.programs.get(&self.program).is_some_and(|p| p.linked.is_some())
    }

    /// OpenGL's own uniform `name` (gl_ModelViewMatrix...), by register.
    pub fn builtin_uniform(&self, name: &str, ty: &Type) -> Vec<[f32; 4]> {
        let modelview = *self.modelview.last().unwrap_or(&IDENTITY);
        let projection = *self.projection.last().unwrap_or(&IDENTITY);
        let mvp = multiply(&projection, &modelview);
        let m4 = |m: Matrix| columns(&m, 4);
        let regs = ty.regs() as usize;
        let mut out = match name {
            "gl_ModelViewMatrix" => m4(modelview),
            "gl_ProjectionMatrix" => m4(projection),
            "gl_ModelViewProjectionMatrix" => m4(mvp),
            "gl_ModelViewMatrixInverse" => m4(invert(&modelview)),
            "gl_ProjectionMatrixInverse" => m4(invert(&projection)),
            "gl_ModelViewProjectionMatrixInverse" => m4(invert(&mvp)),
            "gl_ModelViewMatrixTranspose" => m4(transpose(&modelview)),
            "gl_ProjectionMatrixTranspose" => m4(transpose(&projection)),
            "gl_ModelViewProjectionMatrixTranspose" => m4(transpose(&mvp)),
            "gl_ModelViewMatrixInverseTranspose" => m4(transpose(&invert(&modelview))),
            "gl_NormalMatrix" => columns(&transpose(&invert(&modelview)), 3),
            "gl_TextureMatrix" => {
                let mut v = m4(*self.texture_matrix.last().unwrap_or(&IDENTITY));
                for _ in 1..8 {
                    v.extend(m4(IDENTITY));
                }
                v
            }
            "gl_LightSource" => {
                let mut v = Vec::new();
                for l in &self.lights {
                    let p = l.position;
                    let to_light = if p[3] == 0.0 { [p[0], p[1], p[2]] } else { [p[0], p[1], p[2] - 1.0] };
                    let len = (to_light[0] * to_light[0] + to_light[1] * to_light[1] + (to_light[2] + 1.0) * (to_light[2] + 1.0)).sqrt().max(1e-6);
                    let half = [to_light[0] / len, to_light[1] / len, (to_light[2] + 1.0) / len, 0.0];
                    v.extend([l.ambient, l.diffuse, l.specular, l.position, half, [0.0, 0.0, -1.0, 0.0]]);
                    for x in [0.0, 180.0, -1.0, l.attenuation[0], l.attenuation[1], l.attenuation[2]] {
                        v.push([x, 0.0, 0.0, 0.0]);
                    }
                }
                v
            }
            "gl_FrontMaterial" | "gl_BackMaterial" => {
                let m = &self.material;
                vec![m.emission, m.ambient, m.diffuse, m.specular, [m.shininess, 0.0, 0.0, 0.0]]
            }
            "gl_LightModel" => vec![self.light_model_ambient],
            "gl_FrontLightModelProduct" | "gl_BackLightModelProduct" => {
                let m = &self.material;
                let a = self.light_model_ambient;
                vec![[m.emission[0] + m.ambient[0] * a[0], m.emission[1] + m.ambient[1] * a[1], m.emission[2] + m.ambient[2] * a[2], m.diffuse[3]]]
            }
            "gl_FrontLightProduct" | "gl_BackLightProduct" => {
                let m = &self.material;
                let mul = |x: [f32; 4], y: [f32; 4]| -> [f32; 4] { core::array::from_fn(|i| x[i] * y[i]) };
                self.lights.iter().flat_map(|l| [mul(l.ambient, m.ambient), mul(l.diffuse, m.diffuse), mul(l.specular, m.specular)]).collect()
            }
            "gl_DepthRange" => {
                let (n, f) = self.depth_range;
                vec![[n, 0.0, 0.0, 0.0], [f, 0.0, 0.0, 0.0], [f - n, 0.0, 0.0, 0.0]]
            }
            _ => Vec::new(),
        };
        out.resize(regs, [0.0; 4]);
        out
    }

    /// cb0 for a draw: the program's uniforms, OpenGL's own, and the
    /// uniform buffers bound to its blocks.
    fn program_constants(&self, linked: &Linked, mut constants: Vec<[u32; 4]>, block_bindings: &[u32]) -> Vec<[u32; 4]> {
        constants.resize(linked.layout.registers as usize, [0; 4]);
        for u in linked.layout.uniforms.iter().filter(|u| u.builtin) {
            for (i, v) in self.builtin_uniform(&u.name, &u.ty).iter().enumerate() {
                if let Some(slot) = constants.get_mut(u.reg as usize + i) {
                    *slot = v.map(f32::to_bits);
                }
            }
        }
        for (index, block) in linked.layout.blocks.iter().enumerate() {
            let binding = block_bindings.get(index).copied().unwrap_or(0) as usize;
            let Some(&(buffer, offset, _size)) = self.uniform_buffers.get(binding) else { continue };
            let Some(data) = self.objects.buffers.get(&buffer).map(|b| &b.data) else { continue };
            for &(byte, reg, n) in &block.map {
                let Some(slot) = constants.get_mut(reg as usize) else { continue };
                for c in 0..usize::from(n) {
                    let at = (offset + byte) as usize + 4 * c;
                    if let Some(b) = data.get(at..at + 4) {
                        slot[c] = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                    }
                }
            }
        }
        constants
    }

    /// Draw a primitive of program-shaded vertices.
    pub fn draw_program(&mut self, mode: u32, vertices: &[ShadedVertex]) {
        if let Some(mut pass) = self.begin_program(mode, vertices) {
            pass.run();
            pass.finish(self);
        }
    }

    /// Run the vertex stage of a draw with the current program, and take
    /// the rest of it out of the context (`begin_pass`).
    pub(super) fn begin_program(&mut self, mode: u32, vertices: &[ShadedVertex]) -> Option<Pass> {
        let program = self.objects.programs.get(&self.program)?;
        let linked = program.linked.clone()?;
        let constants = self.program_constants(&linked, program.constants.clone(), &program.block_bindings);
        let sampler_units = program.sampler_units.clone();
        let attributes = program.attributes.clone();
        // The vertex stage.
        let mut sizes = Vec::new();
        let mut flat = Vec::new();
        let transformed: Vec<Vertex> = match &linked.vertex {
            Some(vs) => {
                let sources = vertex_sources(vs, &attributes);
                let mut inv = Invocation::new(&vs.shader);
                let point_size = vs.outputs.iter().find(|o| o.name == "gl_PointSize").map(|o| o.reg as usize);
                let program_size = self.is_enabled(0x8642);
                for o in &vs.outputs {
                    for r in o.reg..o.reg + o.ty.regs() {
                        let at = r as usize * 4;
                        if flat.len() < at + 4 {
                            flat.resize(at + 4, false);
                        }
                        flat[at..at + 4].fill(o.flat);
                    }
                }
                let textures = core::mem::take(&mut self.textures);
                let mut out = Vec::with_capacity(vertices.len());
                {
                    let bound = Bound { constants: &constants, textures: &textures, units: &self.texture_units(), sampler_units: &sampler_units };
                    for v in vertices {
                        for (reg, source) in &sources {
                            if let Some(slot) = inv.inputs.get_mut(*reg) {
                                *slot = vertex_input(v, *source);
                            }
                        }
                        if dxbc::execute(&vs.shader, &mut inv, &bound).is_err() {
                            inv.outputs.iter_mut().for_each(|o| *o = [0; 4]);
                        }
                        let position = floats(inv.outputs.first().copied().unwrap_or([0; 4]));
                        let mut values: Vec<f32> = inv.outputs.iter().flat_map(|o| floats(*o)).collect();
                        if linked.fragment.is_none() {
                            // The fixed function reads a colour and coordinates.
                            let find = |name: &str| vs.outputs.iter().find(|o| o.name == name).map(|o| o.reg as usize);
                            let color = find("gl_FrontColor").map_or([1.0; 4], |r| floats(inv.outputs[r]));
                            let tex = find("gl_TexCoord").map_or([0.0, 0.0, 0.0, 1.0], |r| floats(inv.outputs[r]));
                            values = color.iter().chain(tex.iter()).copied().collect();
                        }
                        sizes.push(match (point_size, program_size) {
                            (Some(r), true) => f32::from_bits(inv.outputs[r][0]),
                            _ => self.point_size,
                        });
                        out.push(Vertex::new(position, values));
                    }
                }
                self.textures = textures;
                out
            }
            None => vertices
                .iter()
                .map(|v| {
                    sizes.push(self.point_size);
                    self.transform_vertex_public(&v.fixed)
                })
                .collect(),
        };
        if linked.fragment.is_none() {
            flat.clear();
        }
        // The fragment stage.
        let fragment = linked.fragment.as_ref().map(|fs| {
            let inputs = fragment_sources(fs, linked.vertex.as_ref());
            let units = self.texture_units();
            // A program that only mixes its texels by constants (VLC's
            // YUV to RGB): shaded by its affine forms, not interpreted.
            let affine = if fast_path() && !self.interpret {
                let none = HashMap::new();
                let bound = Bound { constants: &constants, textures: &none, units: &units, sampler_units: &sampler_units };
                Affine::analyse(&fs.shader.program, &bound)
            } else {
                None
            };
            if super::api::frames::trace() {
                // Said once a program.
                static LAST: std::sync::Mutex<usize> = std::sync::Mutex::new(0);
                let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
                let this = Rc::as_ptr(&linked) as usize;
                if *last != this {
                    *last = this;
                    eprintln!("[gl frames] program {:#x}: {}", this, if affine.is_some() { "affine" } else { "interpreted" });
                }
            }
            FragmentProgram {
                invocation: Invocation::new(&fs.shader),
                inputs,
                constants,
                sampler_units,
                units,
                affine,
                scratch: Vec::new(),
                textures: HashMap::new(),
                height: self.height,
                early_depth: !fs.writes_depth && !fs.uses_discard,
                linked: linked.clone(),
            }
        });
        let mut setup = self.setup_public();
        setup.flat = flat;
        let program = fragment.map(Box::new);
        self.begin_pass(mode, transformed, sizes, setup, program)
    }

    /// The texture bound to each unit.
    pub fn texture_units(&self) -> [u32; 16] {
        let mut units = self.units;
        if let Some(u) = units.get_mut(self.active_texture as usize) {
            *u = self.bound_texture;
        }
        units
    }
}

/// One sample of [`FragmentProgram::fill_rect`]: a texture read in
/// integers, its coordinates stepped in 32.32 fixed point.
struct RectSample<'t> {
    texels: &'t [u32],
    width: i32,
    height: i32,
    linear: bool,
    address: (Address, Address),
    border: u32,
    /// Texel x and y (less half a texel when filtered) as planes
    /// a + b·x + c·y over pixel centres.
    u: [f64; 3],
    v: [f64; 3],
    /// The components (shifts in ARGB) the colour uses.
    shifts: Vec<(u8, u32)>,
}

impl RectSample<'_> {
    #[inline]
    fn texel(&self, x: i32, y: i32) -> u32 {
        match (raster::texture::address(x, self.width, self.address.0), raster::texture::address(y, self.height, self.address.1)) {
            (Some(x), Some(y)) => self.texels[(y * self.width + x) as usize],
            _ => self.border,
        }
    }
}

/// Fixed-point scale of the colour's weights (2^12) and of a filtered
/// texel component (component · 256): a channel is their product, 2^20.
const WEIGHT_BITS: u32 = 12;
const CHANNEL_SHIFT: u32 = 20;

impl FragmentProgram {
    /// Shade every pixel of `rect` (a rectangle two triangles tile, its
    /// values `plane(i)`: a + b·x + c·y at pixel centres) into `color`
    /// (`width` pixels a row, top row first) in integers: when the program
    /// is affine, its colour is its texels' alone, and its textures are
    /// plain 2D ones. A 1080p frame of VLC's interpreted took 2.9 s on
    /// the bare-metal kernel, whose code has no SSE: every float operation
    /// there is a call (#161). False, with nothing written, otherwise.
    pub(super) fn fill_rect(&self, rect: raster::Rect, plane: &dyn Fn(usize) -> Option<[f64; 3]>, color: &mut [u32], width: u32) -> bool {
        use crate::win32::d3d11::dxbc::affine::{Linear, Term};
        let Some(affine) = &self.affine else { return false };
        if affine.samples() > 4 || rect.x0 >= rect.x1 || rect.y0 >= rect.y1 || (rect.y1 as u32) * width > color.len() as u32 || rect.x1 as u32 > width {
            return false;
        }
        let bound = Bound { constants: &self.constants, textures: &self.textures, units: &self.units, sampler_units: &self.sampler_units };
        let input_plane = |reg: u32, comp: u8| -> Option<[f64; 3]> {
            let source = self.inputs.iter().find(|(r, _)| *r == reg as usize).map_or(Source::Zero, |(_, s)| *s);
            match source {
                Source::Values(at) => plane(at + comp as usize),
                Source::FragCoord => match comp {
                    0 => Some([0.0, 1.0, 0.0]),
                    1 => Some([f64::from(self.height), 0.0, -1.0]),
                    _ => None,
                },
                Source::PointCoord => Some([[0.5, 0.5, 0.0, 0.0][comp as usize & 3], 0.0, 0.0]),
                Source::Zero => Some([0.0; 3]),
                Source::FrontFacing => None,
            }
        };
        let form_plane = |l: &Linear| -> Option<[f64; 3]> {
            let mut p = [f64::from(l.constant), 0.0, 0.0];
            for &(term, w) in &l.terms {
                let Term::Input(reg, comp) = term else { return None };
                let q = input_plane(reg, comp)?;
                for i in 0..3 {
                    p[i] += f64::from(w) * q[i];
                }
            }
            Some(p)
        };
        // The colour: per channel, a constant and weights of texel
        // components, in fixed point.
        let Some(out) = affine.output_form(0) else { return false };
        let mut channels: [(i64, Vec<(usize, u32, i64)>); 4] = Default::default();
        let shift_of = |comp: u8| [16u32, 8, 0, 24][comp as usize & 3];
        let mut used: Vec<Vec<(u8, u32)>> = vec![Vec::new(); affine.samples()];
        for (channel, form) in channels.iter_mut().zip(&out) {
            channel.0 = (f64::from(form.constant) * 255.0 * f64::from(1u32 << CHANNEL_SHIFT)).round() as i64;
            for &(term, w) in &form.terms {
                let Term::Texel(n, comp) = term else { return false };
                let weight = (f64::from(w) * f64::from(1u32 << WEIGHT_BITS)).round() as i64;
                let shift = shift_of(comp);
                if !used[n].iter().any(|&(c, _)| c == comp) {
                    used[n].push((comp, shift));
                }
                channel.1.push((n, shift, weight));
            }
        }
        let mut samples = Vec::new();
        for (form, shifts) in affine.sample_forms().iter().zip(used) {
            let Some(t) = bound.texture(form.texture) else { return false };
            if t.depth.is_some() || form.level.is_some_and(|l| l.round() != 0.0 && !t.levels.is_empty()) {
                return false;
            }
            let sampler = t.sampler();
            let (Some(u), Some(v)) = (form_plane(&form.coord[0]), form_plane(&form.coord[1])) else { return false };
            let half = if sampler.linear { 0.5 } else { 0.0 };
            let (w, h) = (f64::from(t.width), f64::from(t.height));
            samples.push(RectSample {
                texels: &t.texels,
                width: t.width as i32,
                height: t.height as i32,
                linear: sampler.linear,
                address: (sampler.address_u, sampler.address_v),
                border: raster::pack_argb(sampler.border),
                u: [u[0] * w - half, u[1] * w, u[2] * w],
                v: [v[0] * h - half, v[1] * h, v[2] * h],
                shifts,
            });
        }
        const ONE: f64 = 4_294_967_296.0;
        let mut at = [(0i64, 0i64, 0i64, 0i64); 4];
        // Filtered components of each sample, by ARGB shift.
        let mut texel = [[0i64; 32]; 4];
        for py in rect.y0..rect.y1 {
            let y = f64::from(py) + 0.5;
            let x = f64::from(rect.x0) + 0.5;
            for (s, a) in samples.iter().zip(at.iter_mut()) {
                *a = (
                    ((s.u[0] + s.u[1] * x + s.u[2] * y) * ONE) as i64,
                    (s.u[1] * ONE) as i64,
                    ((s.v[0] + s.v[1] * x + s.v[2] * y) * ONE) as i64,
                    (s.v[1] * ONE) as i64,
                );
            }
            let row = &mut color[(py as u32 * width) as usize..][..width as usize];
            for pixel in &mut row[rect.x0 as usize..rect.x1 as usize] {
                for ((s, a), out) in samples.iter().zip(at.iter_mut()).zip(texel.iter_mut()) {
                    let (x0, y0) = ((a.0 >> 32) as i32, (a.2 >> 32) as i32);
                    if s.linear {
                        let (fx, fy) = ((a.0 >> 24) & 0xFF, (a.2 >> 24) & 0xFF);
                        let (p, q, r, t) = (s.texel(x0, y0), s.texel(x0 + 1, y0), s.texel(x0, y0 + 1), s.texel(x0 + 1, y0 + 1));
                        for &(_, shift) in &s.shifts {
                            let c = |v: u32| i64::from((v >> shift) & 0xFF);
                            let top = c(p) * (256 - fx) + c(q) * fx;
                            let bottom = c(r) * (256 - fx) + c(t) * fx;
                            out[shift as usize] = (top * (256 - fy) + bottom * fy) >> 8;
                        }
                    } else {
                        let p = s.texel(x0, y0);
                        for &(_, shift) in &s.shifts {
                            out[shift as usize] = i64::from((p >> shift) & 0xFF) << 8;
                        }
                    }
                    a.0 += a.1;
                    a.2 += a.3;
                }
                let channel = |c: &(i64, Vec<(usize, u32, i64)>)| -> u32 {
                    let mut sum = c.0 + (1 << (CHANNEL_SHIFT - 1));
                    for &(n, shift, weight) in &c.1 {
                        sum += weight * texel[n][shift as usize];
                    }
                    (sum >> CHANNEL_SHIFT).clamp(0, 255) as u32
                };
                *pixel = channel(&channels[3]) << 24 | channel(&channels[0]) << 16 | channel(&channels[1]) << 8 | channel(&channels[2]);
            }
        }
        true
    }


    /// Shade a fragment: its colour and depth, or None (discarded).
    pub(super) fn shade(&mut self, f: &raster::Fragment) -> Option<([f32; 4], Option<f32>)> {
        let FragmentProgram { linked, invocation, inputs, constants, sampler_units, units, textures, height, affine, scratch, .. } = self;
        let fs = linked.fragment.as_ref()?;
        let bound = Bound { constants, textures, units, sampler_units };
        if let Some(affine) = affine {
            let input = |reg: u32, c: u8| {
                let source = inputs.iter().find(|(r, _)| *r == reg as usize).map_or(Source::Zero, |(_, s)| *s);
                f32::from_bits(input_value(source, f, *height, c as usize))
            };
            affine.run(input, &bound, scratch, &mut invocation.outputs);
            return Some((floats(invocation.outputs.first().copied().unwrap_or([0; 4])), None));
        }
        for (reg, source) in inputs.iter() {
            let Some(slot) = invocation.inputs.get_mut(*reg) else { continue };
            *slot = core::array::from_fn(|c| input_value(*source, f, *height, c));
        }
        if dxbc::execute(&fs.shader, invocation, &bound).is_err() || invocation.discarded {
            return None;
        }
        let color = floats(invocation.outputs.first().copied().unwrap_or([0; 4]));
        Some((color, invocation.depth))
    }
}

/// Where each vertex shader input comes from.
fn vertex_sources(vs: &StageCode, attributes: &[(String, Type, u32)]) -> Vec<(usize, VertexSource)> {
    let mut out = Vec::new();
    for input in &vs.inputs {
        let base = input.reg as usize;
        let source = match input.name.as_str() {
            "gl_Vertex" => VertexSource::Position,
            "gl_Color" => VertexSource::Color,
            "gl_Normal" => VertexSource::Normal,
            "gl_VertexID" => VertexSource::VertexId,
            "gl_InstanceID" => VertexSource::InstanceId,
            n if n.starts_with("gl_MultiTexCoord") => VertexSource::TexCoord(n[16..].parse().unwrap_or(0)),
            n if n.starts_with("gl_") => VertexSource::Zero,
            n => match attributes.iter().find(|(a, _, _)| a == n) {
                Some((_, ty, location)) => {
                    // A matrix attribute takes a location per column.
                    for r in 1..ty.regs() as usize {
                        out.push((base + r, VertexSource::Generic(*location as usize + r)));
                    }
                    VertexSource::Generic(*location as usize)
                }
                None => VertexSource::Zero,
            },
        };
        out.push((base, source));
    }
    out
}

fn vertex_input(v: &ShadedVertex, source: VertexSource) -> [u32; 4] {
    let bits = |a: [f32; 4]| a.map(f32::to_bits);
    match source {
        VertexSource::Position => bits(v.fixed.position),
        VertexSource::Color => bits(v.fixed.color),
        VertexSource::Normal => bits([v.fixed.normal[0], v.fixed.normal[1], v.fixed.normal[2], 0.0]),
        VertexSource::TexCoord(0) => bits(v.fixed.texcoord),
        VertexSource::TexCoord(_) => bits([0.0, 0.0, 0.0, 1.0]),
        VertexSource::Generic(l) => v.generic.get(l).copied().unwrap_or([0, 0, 0, 1.0f32.to_bits()]),
        VertexSource::VertexId => [v.id; 4],
        VertexSource::InstanceId => [v.instance; 4],
        VertexSource::Zero => [0; 4],
    }
}

/// Where each fragment shader input comes from: the vertex shader's
/// output of its name (gl_Color from gl_FrontColor...), or, without a
/// vertex shader, the fixed function's colour and coordinates.
fn fragment_sources(fs: &StageCode, vs: Option<&StageCode>) -> Vec<(usize, Source)> {
    let mut out = Vec::new();
    for input in &fs.inputs {
        let special = match input.name.as_str() {
            "gl_FragCoord" => Some(Source::FragCoord),
            "gl_FrontFacing" => Some(Source::FrontFacing),
            "gl_PointCoord" => Some(Source::PointCoord),
            "gl_PrimitiveID" => Some(Source::Zero),
            _ => None,
        };
        if let Some(s) = special {
            out.push((input.reg as usize, s));
            continue;
        }
        let from = match input.name.as_str() {
            "gl_Color" => "gl_FrontColor",
            "gl_SecondaryColor" => "gl_FrontSecondaryColor",
            n => n,
        };
        for r in 0..input.ty.regs() as usize {
            let source = match vs {
                Some(vs) => match vs.outputs.iter().find(|o| o.name == from) {
                    Some(o) if r < o.ty.regs() as usize => Source::Values((o.reg as usize + r) * 4),
                    _ => Source::Zero,
                },
                // The fixed function's values: colour, then coordinates.
                None => match (from, r) {
                    ("gl_FrontColor", 0) => Source::Values(0),
                    ("gl_TexCoord", 0) => Source::Values(4),
                    _ => Source::Zero,
                },
            };
            out.push((input.reg as usize + r, source));
        }
    }
    out
}
