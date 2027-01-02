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

pub(super) mod geometry;
pub(super) mod lanes;
pub(super) mod many;
mod plain;
pub(super) mod rect;
pub(super) mod spans;

use super::{
    clip::MAX_CLIP_PLANES,
    context::{Pass, *},
    fixed::UNITS,
    glsl::{Linked, StageCode, Type},
    objects::MAX_ATTRIBS,
};
use crate::win32::{
    d3d11::dxbc::{
        self,
        affine::Affine,
        wide::{sample_each, WIDE},
        Bindings, Invocation, Lod,
    },
    raster::{
        self,
        texture::{Address, Sampler},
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
    SecondaryColor,
    Normal,
    TexCoord(usize),
    FogCoord,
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
    /// Its samples need derivatives: the quad's neighbours run first (a
    /// fragment at a time) or as helper lanes (a quad at a time).
    derivatives: bool,
    /// Its fragments of triangles run a 2x2 quad at a time (#323), here:
    /// an interpreted program `dxbc::quad` takes.
    pub(super) quad: Option<dxbc::Quad>,
    /// The instructions its quads run when the draw's uniforms decide
    /// its flow (`dxbc::Straight`, #2202).
    straight: Option<dxbc::Straight>,
    /// Its textures are all plain 2D ones, sampled by their own
    /// parameters (what `fill_rect` reads).
    pub(super) plain: bool,
}

/// Whether simple programs take the affine path (OTW_GL_INTERPRET=1:
/// every program through the interpreter, to compare).
fn fast_path() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    !*OFF.get_or_init(|| std::env::var_os("OTW_GL_INTERPRET").is_some_and(|v| v != "0"))
}

#[cfg(test)]
thread_local! {
    /// Tests: shade a fragment at a time, as before #323 (to compare).
    pub(super) static FRAGMENT_AT_A_TIME: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    /// Tests: the quads shaded, their helper lanes and their pixel lanes.
    pub(super) static QUADS: core::cell::Cell<(u32, u32, u32)> = const { core::cell::Cell::new((0, 0, 0)) };
    /// Tests: every sample through `Texture::sample` (`plain`, to compare).
    pub(super) static NO_PLAIN: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    /// Tests: no straight runs (`dxbc::Straight`, to compare).
    pub(super) static NO_STRAIGHT: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    /// Tests: the draws whose quads had a straight run.
    pub(super) static STRAIGHT_DRAWS: core::cell::Cell<u32> = const { core::cell::Cell::new(0) };
}

/// Whether quads run straight when they can (`dxbc::Straight`; tests:
/// not with `NO_STRAIGHT`, to compare).
fn straight_runs() -> bool {
    #[cfg(test)]
    if NO_STRAIGHT.with(core::cell::Cell::get) {
        return false;
    }
    true
}

/// Whether interpreted programs run a quad at a time.
fn quads_on() -> bool {
    #[cfg(test)]
    if FRAGMENT_AT_A_TIME.with(core::cell::Cell::get) {
        return false;
    }
    true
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
pub(super) struct Bound<'a> {
    constants: &'a [[u32; 4]],
    textures: &'a HashMap<u32, Texture>,
    units: &'a [u32; 16],
    sampler_units: &'a [u32],
    /// The first sampler slots' textures when they are plain 2D ones
    /// (`plain::Plain`, `with_plain`).
    plain: [Option<plain::Plain<'a>>; 4],
    /// What the slots' buffer samplers read (`texbuffer::views`; empty
    /// without one).
    buffers: Vec<Option<super::texbuffer::View<'a>>>,
}

impl<'a> Bound<'a> {
    fn new(constants: &'a [[u32; 4]], textures: &'a HashMap<u32, Texture>, units: &'a [u32; 16], sampler_units: &'a [u32]) -> Self {
        Bound { constants, textures, units, sampler_units, plain: [None; 4], buffers: Vec::new() }
    }

    /// With the buffers its buffer samplers read.
    fn with_buffers(mut self, buffers: Vec<Option<super::texbuffer::View<'a>>>) -> Self {
        self.buffers = buffers;
        self
    }

    /// With its plain textures resolved (once for many samples: a quad's),
    /// unless `on` is false (tests: `NO_PLAIN`).
    fn with_plain(mut self, on: bool) -> Self {
        if !on {
            return self;
        }
        for slot in 0..self.plain.len().min(self.sampler_units.len()) {
            self.plain[slot] = self.texture(slot as u32).and_then(plain::Plain::of);
        }
        self
    }

    fn texture(&self, slot: u32) -> Option<&'a Texture> {
        let unit = *self.sampler_units.get(slot as usize)?;
        let name = *self.units.get(unit as usize)?;
        self.textures.get(&name).filter(|t| t.width > 0 && t.height > 0)
    }
}

impl Bindings for Bound<'_> {
    fn constant(&self, _slot: u32, index: u32) -> [u32; 4] {
        self.constants.get(index as usize).copied().unwrap_or([0; 4])
    }

    fn sample(&self, texture: u32, _sampler: u32, coord: [f32; 4], lod: Lod, compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        // A plain texture sampled without a level of detail (none known,
        // no bias) or a comparison: its base level filtered, as below.
        if let (Some(Some(p)), Lod::Gradient { ddx, ddy, bias }) = (self.plain.get(texture as usize), lod) {
            if ddx == [0.0; 4] && ddy == [0.0; 4] && bias == 0.0 && (compare.is_none() || !p.compares) {
                return p.sample(coord, offset);
            }
        }
        let Some(t) = self.texture(texture) else { return [0.0, 0.0, 0.0, 1.0] };
        // The level of detail: textureLod's, or from the derivatives
        // (when the neighbours ran, else 0: none known).
        let lod = match lod {
            Lod::Level(l) => Some(l),
            Lod::Gradient { ddx, ddy, bias } => {
                if ddx == [0.0; 4] && ddy == [0.0; 4] {
                    (bias != 0.0).then_some(bias)
                } else {
                    Some(t.lod(ddx, ddy, coord) + bias)
                }
            }
        };
        // A shadow sampler compares only when its texture says so (or
        // has depth texels; GL_TEXTURE_COMPARE_MODE left unset).
        let compare = compare.filter(|_| t.depth.is_some() || t.params().compare_mode != 0);
        // An integer texture's texels are their integers' bits, which an
        // isampler's result is read as.
        t.sample(coord, lod, compare, offset)
    }

    fn sample_wide(&self, texture: u32, sampler: u32, coord: &[[f32; WIDE]; 4], offset: [i32; 3], n: usize, out: &mut [[f32; WIDE]; 4]) {
        match self.plain.get(texture as usize) {
            Some(Some(p)) => p.sample_wide(coord, offset, n, out),
            _ => sample_each(self, texture, sampler, coord, offset, n, out),
        }
    }

    fn load(&self, texture: u32, coord: [i32; 4], offset: [i32; 3]) -> [u32; 4] {
        // A buffer texture's element (one index, no level).
        if let Some(Some(view)) = self.buffers.get(texture as usize) {
            return view.fetch(coord[0]);
        }
        let Some(t) = self.texture(texture) else { return [0; 4] };
        // texelFetchOffset's offset (0 otherwise; an array's layer has none).
        let coord = [coord[0].wrapping_add(offset[0]), coord[1].wrapping_add(offset[1]), coord[2].wrapping_add(offset[2]), coord[3]];
        if t.samples > 0 {
            // A multisample texture's: the fourth coordinate is the sample.
            return t.fetch_sample(coord[0], coord[1], coord[2], coord[3]).map_or([0; 4], |texel| t.swizzled_bits(texel));
        }
        t.fetch(coord[0], coord[1], coord[2], coord[3].max(0) as usize).map_or([0; 4], |texel| t.swizzled_bits(texel))
    }

    fn resinfo(&self, texture: u32, mip: u32) -> [f32; 4] {
        if let Some(Some(view)) = self.buffers.get(texture as usize) {
            return [view.len() as f32, 1.0, 1.0, 1.0];
        }
        let Some(t) = self.texture(texture) else { return [0.0; 4] };
        t.size_of(mip as usize)
    }

    fn gather(&self, texture: u32, _sampler: u32, coord: [f32; 4], channel: u32, compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
        let Some(t) = self.texture(texture) else {
            let v = if compare.is_some() { 0.0 } else { [0.0, 0.0, 0.0, 1.0][channel as usize & 3] };
            return [v; 4];
        };
        let compare = compare.filter(|_| t.depth.is_some() || t.params().compare_mode != 0);
        if compare.is_some() {
            return t.gather(coord, channel, compare, offset);
        }
        t.gathered_channel(channel).map_or_else(|v| [v; 4], |channel| t.gather(coord, channel, compare, offset))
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

    /// The back material for a gl_Back... uniform, else the front.
    fn material_named(&self, name: &str) -> &super::context::Material {
        if name.starts_with("gl_Back") { &self.back_material } else { &self.material }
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
            "gl_TextureMatrix" => (0..UNITS).flat_map(|i| m4(*self.unit_state(i).matrix.last().unwrap_or(&IDENTITY))).collect(),
            "gl_Fog" => {
                // color, density, start, end, scale (1 / (end - start)).
                let f = &self.fog;
                let scale = if f.end != f.start { 1.0 / (f.end - f.start) } else { 0.0 };
                let one = |x: f32| [x, 0.0, 0.0, 0.0];
                vec![f.color, one(f.density), one(f.start), one(f.end), one(scale)]
            }            "gl_LightSource" => {
                let mut v = Vec::new();
                for l in &self.lights {
                    let p = l.position;
                    let to_light = if p[3] == 0.0 { [p[0], p[1], p[2]] } else { [p[0], p[1], p[2] - 1.0] };
                    let len = (to_light[0] * to_light[0] + to_light[1] * to_light[1] + (to_light[2] + 1.0) * (to_light[2] + 1.0)).sqrt().max(1e-6);
                    let half = [to_light[0] / len, to_light[1] / len, (to_light[2] + 1.0) / len, 0.0];
                    let [dx, dy, dz] = l.spot_direction;
                    v.extend([l.ambient, l.diffuse, l.specular, l.position, half, [dx, dy, dz, 0.0]]);
                    let cos_cutoff = l.spot_cutoff.to_radians().cos();
                    for x in [l.spot_exponent, l.spot_cutoff, cos_cutoff, l.attenuation[0], l.attenuation[1], l.attenuation[2]] {
                        v.push([x, 0.0, 0.0, 0.0]);
                    }
                }
                v
            }
            "gl_FrontMaterial" | "gl_BackMaterial" => {
                let m = self.material_named(name);
                vec![m.emission, m.ambient, m.diffuse, m.specular, [m.shininess, 0.0, 0.0, 0.0]]
            }
            "gl_LightModel" => vec![self.light_model_ambient],
            "gl_FrontLightModelProduct" | "gl_BackLightModelProduct" => {
                let m = self.material_named(name);
                let a = self.light_model_ambient;
                vec![[m.emission[0] + m.ambient[0] * a[0], m.emission[1] + m.ambient[1] * a[1], m.emission[2] + m.ambient[2] * a[2], m.diffuse[3]]]
            }
            "gl_FrontLightProduct" | "gl_BackLightProduct" => {
                let m = self.material_named(name);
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
        self.begin_ordered(mode, vertices, Vec::new())
    }

    /// `begin_program` for a draw some of whose vertices are the same one:
    /// `vertices` are the distinct ones, each shaded once, and `order`
    /// which one each vertex of the draw is (empty: each its own).
    pub(super) fn begin_ordered(&mut self, mode: u32, vertices: &[ShadedVertex], mut order: Vec<u32>) -> Option<Pass> {
        let _timer = super::profile::Timer::start(super::profile::Counter::VertexUs);
        super::profile::add(super::profile::Counter::Draws, 1);
        super::profile::add(super::profile::Counter::Vertices, vertices.len() as u64);
        let program = self.objects.programs.get(&self.program)?;
        let linked = program.linked.clone()?;
        let constants = self.program_constants(&linked, program.constants.clone(), &program.block_bindings);
        let (sampler_units, units) = self.resolve_samplers(&linked, &program.sampler_units);
        // Sampler objects bound to the program's units (they decide its
        // textures' filters for the draw).
        let sampler_objects: Vec<Option<super::textures::SamplerParams>> = program
            .sampler_units
            .iter()
            .map(|&unit| self.objects.samplers.get(&self.unit_samplers.get(unit as usize).copied().unwrap_or(0)).copied())
            .collect();
        let attributes = program.attributes.clone();
        // Without a fragment shader the fixed function colours fragments:
        // its texture units and fog read the values in its layout.
        let layout = self.fixed_layout(UNITS, true);
        // The vertex stage.
        let mut sizes = Vec::new();
        let mut flat = Vec::new();
        // The user clip planes: their distances from gl_ClipDistance,
        // else from gl_ClipVertex in eye coordinates, else from
        // gl_Position against the planes taken into clip space.
        let planes = self.clip_planes_enabled();
        let mut distances: Vec<[f32; MAX_CLIP_PLANES]> = Vec::new();
        let clip_space_planes: [[f32; 4]; MAX_CLIP_PLANES] = {
            let inverse = invert(self.projection.last().unwrap_or(&IDENTITY));
            core::array::from_fn(|i| {
                let p = self.clip_planes[i];
                core::array::from_fn(|column| (0..4).map(|row| p[row] * inverse[column * 4 + row]).sum())
            })
        };
        let mut transformed: Vec<Vertex> = match &linked.vertex {
            Some(vs) => {
                let sources = vertex_sources(vs, &attributes);
                let mut inv = Invocation::new(&vs.shader);
                let point_size = vs.outputs.iter().find(|o| o.name == "gl_PointSize").map(|o| o.reg as usize);
                let clip_distance = vs.outputs.iter().find(|o| o.name == "gl_ClipDistance").map(|o| o.reg as usize);
                let clip_vertex = vs.outputs.iter().find(|o| o.name == "gl_ClipVertex").map(|o| o.reg as usize);
                let program_size = self.is_enabled(GL_VERTEX_PROGRAM_POINT_SIZE);
                let two_side = self.is_enabled(GL_VERTEX_PROGRAM_TWO_SIDE);
                for o in &vs.outputs {
                    // glShadeModel(GL_FLAT) flat-shades the built-in
                    // colours a vertex shader writes too (2.14.7).
                    let flat_here = o.flat || (self.shade_flat && is_builtin_colour(&o.name));
                    for r in o.reg..o.reg + o.ty.regs() {
                        let at = r as usize * 4;
                        if flat.len() < at + 4 {
                            flat.resize(at + 4, false);
                        }
                        flat[at..at + 4].fill(flat_here);
                    }
                }
                let textures = core::mem::take(&mut self.textures);
                let mut out = Vec::with_capacity(vertices.len());
                {
                    let bound = Bound::new(&constants, &textures, &units, &sampler_units).with_buffers(super::texbuffer::views(&self.objects, &linked, &units));
                    let mut lanes = lanes::VertexLanes::of(&vs.shader, &bound, vertices.len());
                    let mut ran = false;
                    // Many: on the processors, before the rest (`many`).
                    let shaded = many::outputs(&vs.shader, &bound, &sources, lanes.as_ref(), vertices);
                    let registers = inv.outputs.len();
                    for (i, v) in vertices.iter().enumerate() {
                        // Four vertices at a time, else one (`lanes`).
                        if let (0, Some(lanes), None) = (i % 4, lanes.as_mut(), &shaded) {
                            ran = lanes.run(&vs.shader, &bound, &sources, &vertices[i..(i + 4).min(vertices.len())]);
                        }
                        if let Some(shaded) = &shaded {
                            inv.outputs.copy_from_slice(&shaded[i * registers..(i + 1) * registers]);
                        } else if let (true, Some(lanes)) = (ran, lanes.as_ref()) {
                            for (o, given) in inv.outputs.iter_mut().zip(lanes.outputs(i % 4)) {
                                *o = *given;
                            }
                        } else {
                            for (reg, source) in &sources {
                                if let Some(slot) = inv.inputs.get_mut(*reg) {
                                    *slot = vertex_input(v, *source);
                                }
                            }
                            if dxbc::execute(&vs.shader, &mut inv, &bound).is_err() {
                                inv.outputs.iter_mut().for_each(|o| *o = [0; 4]);
                            }
                        }
                        let position = floats(inv.outputs.first().copied().unwrap_or([0; 4]));
                        if planes != 0 {
                            distances.push(match (clip_distance, clip_vertex) {
                                (Some(r), _) => core::array::from_fn(|i| if planes & (1 << i) != 0 { f32::from_bits(inv.outputs.get(r + i).map_or(0, |o| o[0])) } else { 0.0 }),
                                (None, Some(r)) => self.eye_distances(planes, floats(inv.outputs[r])),
                                (None, None) => core::array::from_fn(|i| {
                                    let p = clip_space_planes[i];
                                    if planes & (1 << i) != 0 { p[0] * position[0] + p[1] * position[1] + p[2] * position[2] + p[3] * position[3] } else { 0.0 }
                                }),
                            });
                        }
                        let mut values: Vec<f32> = inv.outputs.iter().flat_map(|o| floats(*o)).collect();
                        if linked.fragment.is_none() {
                            // The fixed function reads a colour and coordinates.
                            let find = |name: &str| vs.outputs.iter().find(|o| o.name == name).map(|o| o.reg as usize);
                            let color = find("gl_FrontColor").map_or([1.0; 4], |r| floats(inv.outputs[r]));
                            let tex = |unit: usize| find("gl_TexCoord").map_or(NO_TEXCOORD, |r| floats(inv.outputs.get(r + unit).copied().unwrap_or([0; 4])));
                            let fog = find("gl_FogFragCoord").map_or(0.0, |r| floats(inv.outputs[r])[0]);
                            let secondary = find("gl_FrontSecondaryColor").map_or([0.0, 0.0, 0.0, 1.0], |r| floats(inv.outputs[r]));
                            values = color.iter().chain(tex(0).iter()).copied().collect();
                            values.push(fog);
                            values.extend_from_slice(&secondary);
                            for unit in 1..UNITS {
                                values.extend_from_slice(&tex(unit));
                            }
                            // GL_VERTEX_PROGRAM_TWO_SIDE: gl_BackColor
                            // last, as the fixed function's back colour.
                            if two_side {
                                values.extend_from_slice(&find("gl_BackColor").map_or(color, |r| floats(inv.outputs[r])));
                            }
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
                    self.transform_vertex_in(&v.fixed, &layout)
                })
                .collect(),
        };
        // The geometry stage: its primitives are what is drawn, their
        // vertices' values its outputs.
        let geometry = linked.geometry.as_ref().zip(linked.vertex.as_ref()).filter(|_| linked.fragment.is_some());
        // The primitives name the distinct vertices by `order`, where all
        // that follows goes by the primitives; else each vertex of the
        // draw has its own from here on.
        let expanded = (!order.is_empty() && (geometry.is_some() || !self.takes_order(vertices))).then(|| core::mem::take(&mut order));
        if let Some(order) = &expanded {
            let each = |i: &u32| *i as usize;
            transformed = order.iter().map(|i| transformed[each(i)].clone()).collect();
            sizes = order.iter().map(|i| sizes[each(i)]).collect();
            if !distances.is_empty() {
                distances = order.iter().map(|i| distances[each(i)]).collect();
            }
        }
        let (mode, transformed) = match geometry {
            Some((gs, vs)) => {
                let bound = Bound::new(&constants, &self.textures, &units, &sampler_units).with_buffers(super::texbuffer::views(&self.objects, &linked, &units));
                let (mode, emitted) = geometry::run(gs, vs, mode, &transformed, &bound, self.provoking_first);
                let register = |name: &str| gs.outputs.iter().find(|o| o.name == name).map(|o| o.reg as usize * 4);
                let size = register("gl_PointSize").filter(|_| self.is_enabled(GL_VERTEX_PROGRAM_POINT_SIZE));
                sizes = emitted.iter().map(|v| size.and_then(|at| v.values.get(at).copied()).unwrap_or(self.point_size)).collect();
                if planes != 0 {
                    let clip_distance = register("gl_ClipDistance");
                    distances = emitted
                        .iter()
                        .map(|v| {
                            core::array::from_fn(|i| match clip_distance {
                                _ if planes & (1 << i) == 0 => 0.0,
                                Some(at) => v.values.get(at + 4 * i).copied().unwrap_or(0.0),
                                None => (0..4).map(|c| clip_space_planes[i][c] * v.position[c]).sum(),
                            })
                        })
                        .collect();
                }
                flat.clear();
                for o in &gs.outputs {
                    let at = o.reg as usize * 4;
                    let end = at + o.ty.regs() as usize * 4;
                    if flat.len() < end {
                        flat.resize(end, false);
                    }
                    flat[at..end].fill(o.flat);
                }
                (mode, emitted)
            }
            None => (mode, transformed),
        };
        if linked.vertex.is_none() || linked.fragment.is_none() {
            // The fixed function's layout on one side: its colour first,
            // flat by glShadeModel (a back colour follows it, `clip`).
            flat = if self.shade_flat {
                let mut f = vec![true; 4];
                if self.color_sum_enabled() {
                    f.resize(super::fixed_draw::SECONDARY_VALUE + 4, false);
                    f[super::fixed_draw::SECONDARY_VALUE..super::fixed_draw::SECONDARY_VALUE + 4].fill(true);
                }
                f
            } else {
                Vec::new()
            };
        }
        // The fragment stage: its inputs are the outputs of the stage
        // before it.
        let before = geometry.map(|(gs, _)| gs).or(linked.vertex.as_ref());
        let fragment = linked.fragment.as_ref().map(|fs| self.fragment_program(&linked, fs, before, constants, sampler_units, units, &sampler_objects));
        let mut setup = self.setup_public();
        setup.flat = flat;
        let program = fragment.map(Box::new);
        let fixed: Vec<GlVertex> = match &expanded {
            Some(order) => order.iter().map(|&i| vertices[i as usize].fixed).collect(),
            // (Nothing the extras read: `takes_order`.)
            None if !order.is_empty() => Vec::new(),
            None => vertices.iter().map(|v| v.fixed).collect(),
        };
        let mut extras = self.fixed_extras(&fixed);
        extras.order = order;
        if let Some(vs) = &linked.vertex {
            extras.distances = distances;
            (extras.two_side, extras.back) = program_back_colours(vs, linked.fragment.is_some(), self.is_enabled(GL_VERTEX_PROGRAM_TWO_SIDE));
        }
        if geometry.is_some() {
            // (Edge flags and back colours are the vertex stage's.)
            extras.edges = Vec::new();
            (extras.two_side, extras.back) = (false, Vec::new());
        }
        self.begin_pass(mode, transformed, sizes, setup, program, extras)
    }

    /// Whether a draw with the current program goes on by the order of its
    /// distinct `vertices` after its vertex stage: its primitives are
    /// drawn as `begin_pass` lists them, filled, with nothing kept for
    /// each vertex of the draw (clip distances, edge flags, back colours)
    /// and nothing picked instead of drawn.
    fn takes_order(&self, vertices: &[ShadedVertex]) -> bool {
        self.clip_planes_enabled() == 0
            && self.polygon_mode == [GL_FILL, GL_FILL]
            && !self.is_enabled(GL_VERTEX_PROGRAM_TWO_SIDE)
            && !self.two_sided_lighting()
            && !self.picking()
            && vertices.iter().all(|v| v.fixed.edge)
    }

    /// The fragment stage of a draw with program `linked`'s fragment
    /// shader `fs`, its inputs from vertex shader `vs`'s outputs (None:
    /// the fixed function's layout of values, a pixel rectangle's).
    #[allow(clippy::too_many_arguments)]
    fn fragment_program(&self, linked: &Rc<Linked>, fs: &StageCode, vs: Option<&StageCode>, constants: Vec<[u32; 4]>, sampler_units: Vec<u32>, units: [u32; 16], sampler_objects: &[Option<super::textures::SamplerParams>]) -> FragmentProgram {
        let inputs = fragment_sources(fs, vs);
        // A program that only mixes its texels by constants (VLC's
        // YUV to RGB): shaded by its affine forms, not interpreted.
        let mut affine = if fast_path() && !self.interpret {
            let none = HashMap::new();
            let bound = Bound::new(&constants, &none, &units, &sampler_units);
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
        // Derivatives cost three runs a fragment: only when the
        // program takes them itself or a texture's level depends on
        // them.
        let explicit = fs.shader.program.instructions.iter().any(|i| matches!(i.opcode, dxbc::op::DERIV_RTX | dxbc::op::DERIV_RTY | dxbc::op::DERIV_RTX_COARSE..=dxbc::op::DERIV_RTY_FINE | dxbc::op::LOD));
        let slot_textures = || sampler_units.iter().filter_map(|u| units.get(*u as usize)).filter_map(|n| self.textures.get(n));
        // A texture's filters, or its unit's sampler object's.
        let needs_lod = sampler_units.iter().enumerate().any(|(slot, u)| {
            let Some(t) = units.get(*u as usize).and_then(|n| self.textures.get(n)) else { return false };
            match sampler_objects.get(slot).copied().flatten() {
                Some(p) => t.width > 0 && p.needs_lod(t.level_count() > 1),
                None => t.needs_lod(),
            }
        });
        let derivatives = fs.shader.uses_derivatives() && (explicit || needs_lod);
        let plain = slot_textures().all(|t| t.kind() == super::textures::Kind::D2 && t.floats.is_none())
            && units.iter().all(|&n| n == 0 || !self.textures.get(&n).is_some_and(|t| t.kind() != super::textures::Kind::D2))
            && sampler_objects.iter().all(Option::is_none)
            && !derivatives;
        // The affine forms sample 2D textures at their base level by
        // two coordinates: other textures and levels interpret.
        if !plain {
            affine = None;
        }
        let quad = (affine.is_none() && fs.shader.runs_quads() && quads_on()).then(|| {
            let mut quad = dxbc::Quad::new(&fs.shader);
            quad.y_up = true;
            quad
        });
        // Recorded with the draw's uniforms (its samples, which it takes
        // to vary anyway, read no texture).
        let straight = quad.as_ref().filter(|_| straight_runs()).and_then(|_| {
            let none = HashMap::new();
            dxbc::Straight::of(&fs.shader, &Bound::new(&constants, &none, &units, &sampler_units))
        });
        #[cfg(test)]
        if straight.is_some() {
            STRAIGHT_DRAWS.with(|n| n.set(n.get() + 1));
        }
        FragmentProgram {
            derivatives,
            quad,
            straight,
            plain,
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
    }

    /// The fragment stage of the current program for a pixel rectangle's
    /// or a bitmap's fragments (#357; OpenGL 2.1 sections 3.6.4, 3.7 and
    /// 3.11): its fragment shader, reading gl_Color, gl_TexCoord and
    /// gl_FogFragCoord where the fixed function puts them (no vertex
    /// shader runs: they are the raster position's and the pixel's).
    /// None without a program or without a fragment shader.
    pub(super) fn pixel_program(&self) -> Option<Box<FragmentProgram>> {
        let program = self.objects.programs.get(&self.program)?;
        let linked = program.linked.clone()?;
        let fs = linked.fragment.as_ref()?;
        let constants = self.program_constants(&linked, program.constants.clone(), &program.block_bindings);
        let (sampler_units, units) = self.resolve_samplers(&linked, &program.sampler_units);
        let sampler_objects: Vec<Option<super::textures::SamplerParams>> = program
            .sampler_units
            .iter()
            .map(|&unit| self.objects.samplers.get(&self.unit_samplers.get(unit as usize).copied().unwrap_or(0)).copied())
            .collect();
        Some(Box::new(self.fragment_program(&linked, fs, None, constants, sampler_units, units, &sampler_objects)))
    }

    /// Where a program's samplers read: a sampler slot's unit to a
    /// texture by its kind's target (a sampler3D reads the unit's 3D
    /// texture, a samplerCube its cube map...). Returned as the slots'
    /// own units (slot n: unit n) and the texture each names, so the
    /// interpreter and `fill_rect` look them up as before. Units as they
    /// are when there are more slots than units.
    fn resolve_samplers(&self, linked: &Linked, slot_units: &[u32]) -> (Vec<u32>, [u32; 16]) {
        use super::glsl::SamplerKind as K;
        use super::textures::*;
        let plain = self.texture_units();
        if slot_units.len() > plain.len() {
            return (slot_units.to_vec(), plain);
        }
        let mut kinds = vec![K::D2; slot_units.len()];
        for s in &linked.layout.samplers {
            for i in s.index..s.index + s.count {
                if let Some(k) = kinds.get_mut(i as usize) {
                    *k = s.kind;
                }
            }
        }
        let mut units = [0u32; 16];
        for (slot, (&unit, kind)) in slot_units.iter().zip(&kinds).enumerate() {
            let preferred: &[u32] = match kind {
                K::Cube => &[GL_TEXTURE_CUBE_MAP],
                K::D1 => &[GL_TEXTURE_1D],
                K::D3 => &[GL_TEXTURE_3D],
                K::Rect => &[GL_TEXTURE_RECTANGLE, GL_TEXTURE_2D],
                K::Array1 => &[GL_TEXTURE_1D_ARRAY],
                K::Array2 => &[GL_TEXTURE_2D_ARRAY],
                K::Ms | K::MsInteger => &[GL_TEXTURE_2D_MULTISAMPLE, GL_TEXTURE_2D_MULTISAMPLE_ARRAY],
                K::MsArray => &[GL_TEXTURE_2D_MULTISAMPLE_ARRAY],
                K::Buffer | K::BufferInteger => &[super::texbuffer::GL_TEXTURE_BUFFER],
                // Integer and shadow samplers of any shape: the first
                // bound, 2D first.
                _ => &[GL_TEXTURE_2D, GL_TEXTURE_2D_ARRAY, GL_TEXTURE_3D, GL_TEXTURE_CUBE_MAP, GL_TEXTURE_RECTANGLE, GL_TEXTURE_1D, GL_TEXTURE_1D_ARRAY],
            };
            units[slot] = preferred.iter().map(|&t| self.bound_on(unit, t)).find(|&n| n != 0).unwrap_or(0);
        }
        ((0..slot_units.len() as u32).collect(), units)
    }

    /// The sampler objects bound to the units `units` reads, on their
    /// textures for a draw (`Texture::params`).
    pub(super) fn apply_samplers(&self, textures: &mut HashMap<u32, Texture>, slot_units: &[u32], names: &[u32; 16]) {
        for (slot, &unit) in slot_units.iter().enumerate() {
            let sampler = self.unit_samplers.get(unit as usize).copied().unwrap_or(0);
            let Some(params) = self.objects.samplers.get(&sampler) else { continue };
            if let Some(t) = names.get(slot).and_then(|n| textures.get_mut(n)) {
                t.sampler_object = Some(*params);
            }
        }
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

impl FragmentProgram {
    /// Fold what shading with it reads into `h` (#542): its program by
    /// identity (returned, to be held), its uniforms, the textures its
    /// samplers read, by their texels. None when it reads something not
    /// hashed here, or textures so much bigger than the `pixels` it may
    /// shade that hashing them could cost about what shading does (a
    /// texel is hashed in about a hundredth of the time a pixel of VLC's
    /// I420 shader takes; VLC's 1080p planes are 5.5 times its 999x562
    /// window).
    pub(super) fn frame_key(&self, h: &mut super::replay::Fold, pixels: u64) -> Option<Rc<Linked>> {
        let FragmentProgram {
            linked,
            // Made afresh for each draw from the program.
            invocation: _,
            inputs,
            constants,
            sampler_units,
            units,
            textures,
            height,
            early_depth,
            affine,
            scratch: _,
            derivatives,
            quad,
            // Made from the program and the constants.
            straight: _,
            plain,
        } = self;
        h.u64(Rc::as_ptr(linked) as usize as u64);
        h.debug(&(inputs, sampler_units, units, height, early_depth, affine.is_some(), derivatives, quad.is_some(), plain));
        h.u64(constants.len() as u64);
        for c in constants {
            h.u64(u64::from(c[0]) | u64::from(c[1]) << 32);
            h.u64(u64::from(c[2]) | u64::from(c[3]) << 32);
        }
        let mut texels = 0u64;
        let mut seen: Vec<u32> = Vec::new();
        for &unit in sampler_units {
            let name = units.get(unit as usize).copied().unwrap_or(0);
            h.u64(u64::from(name));
            if seen.contains(&name) {
                continue;
            }
            seen.push(name);
            let Some(t) = textures.get(&name) else {
                h.u64(0);
                continue;
            };
            texels += t.texels.len() as u64 + t.levels.iter().map(|l| l.2.len() as u64).sum::<u64>();
            if texels > 16 * pixels + (1 << 22) || !t.frame_key(h) {
                return None;
            }
        }
        Some(linked.clone())
    }

    /// What shading with it takes, for the frame trace (`profile`).
    pub(super) fn describe(&self) -> String {
        let textures: Vec<String> = self
            .sampler_units
            .iter()
            .filter_map(|u| self.units.get(*u as usize))
            .map(|n| match self.textures.get(n) {
                Some(t) => format!("{n}: {}x{} fmt {:#x} min {:#x} mag {:#x} wrap {:#x}/{:#x} levels {} sampler {:?}", t.width, t.height, t.internal, t.min_filter, t.mag_filter, t.wrap_s, t.wrap_t, t.levels.len(), t.sampler_object),
                None => format!("{n}: none"),
            })
            .collect();
        let planned = self.linked.fragment.as_ref().map_or((0, 0, 0), |f| (f.shader.program.instructions.len(), f.shader.planned_instructions(), f.shader.copies_left_out()));
        format!(
            "affine {} quad {} derivatives {} plain {} early_depth {} instructions {} planned {} copies left out {} textures [{}]",
            self.affine.is_some(),
            self.quad.is_some(),
            self.derivatives,
            self.plain,
            self.early_depth,
            planned.0,
            planned.1,
            planned.2,
            textures.join("; ")
        )
    }

    /// Take `context`'s textures for a draw, with the sampler objects
    /// bound to the units it reads.
    pub(super) fn take_textures(&mut self, context: &mut Context) {
        self.textures = core::mem::take(&mut context.textures);
        context.apply_samplers(&mut self.textures, &self.sampler_units, &self.units);
    }

    /// Output `n` of the last fragment shaded (gl_FragData[n], an `out`
    /// at location n; gl_FragColor's colour for any).
    pub(super) fn output(&self, n: usize) -> [f32; 4] {
        let broadcast = self.linked.fragment.as_ref().is_some_and(|fs| fs.broadcast);
        let n = if broadcast { 0 } else { n };
        floats(self.invocation.outputs.get(n).copied().unwrap_or([0; 4]))
    }

    /// Shade a fragment of a triangle whose values `plane` gives anywhere:
    /// with derivatives (its quad's neighbours run first, as Direct3D's
    /// pixel stage does), when the program takes them.
    pub(super) fn shade_at(&mut self, f: &raster::Fragment, plane: Option<&raster::Plane>, flat: &[bool], scratch: &mut Vec<f32>) -> Option<([f32; 4], Option<f32>)> {
        let Some(plane) = plane.filter(|_| self.derivatives) else {
            self.invocation.no_derivatives();
            return self.shade(f);
        };
        let FragmentProgram { linked, invocation, inputs, constants, sampler_units, units, textures, height, .. } = self;
        let fs = linked.fragment.as_ref()?;
        let bound = Bound::new(constants, textures, units, sampler_units);
        let mut recorded = [Vec::new(), Vec::new()];
        for (slot, (x, y)) in recorded.iter_mut().zip([(f.x ^ 1, f.y), (f.x, f.y ^ 1)]) {
            plane.values_at(x, y, flat, &[], f.values, scratch);
            let neighbour = raster::Fragment { x, y, z: f.z, inv_w: f.inv_w, front: f.front, values: scratch, mask: f.mask, dz: f.dz };
            for (reg, source) in inputs.iter() {
                let Some(input) = invocation.inputs.get_mut(*reg) else { continue };
                *input = core::array::from_fn(|c| input_value(*source, &neighbour, *height, c));
            }
            invocation.record_derivatives();
            let _ = dxbc::execute_helper(&fs.shader, invocation, &bound);
            *slot = invocation.take_recorded();
        }
        let [x, y] = recorded;
        let sign = |v: i32| if v & 1 == 0 { 1.0 } else { -1.0 };
        // GL's window y grows upwards, the rasterizer's rows downwards.
        invocation.use_derivatives(x, y, [sign(f.x), -sign(f.y)]);
        for (reg, source) in inputs.iter() {
            let Some(slot) = invocation.inputs.get_mut(*reg) else { continue };
            *slot = core::array::from_fn(|c| input_value(*source, f, *height, c));
        }
        invocation.discarded = false;
        invocation.depth = None;
        if dxbc::execute(&fs.shader, invocation, &bound).is_err() || invocation.discarded {
            return None;
        }
        let color = floats(invocation.outputs.first().copied().unwrap_or([0; 4]));
        Some((color, invocation.depth))
    }

    /// Shade a quad of a primitive's fragments (`lanes`: their places in
    /// `pending`, u32::MAX where the quad's pixel is not one) in lockstep
    /// (#323): a triangle's other pixels run as helpers where `plane` puts
    /// them when the program takes derivatives; a line or a point (no
    /// plane, #334) has none, and its derivatives are 0, as a fragment at
    /// a time. The lanes shaded and kept (not
    /// discarded); `lane` gives each one's results.
    pub(super) fn shade_quad(&mut self, pending: &raster::quads::Quads, lanes: [u32; 4], plane: Option<&raster::Plane>, flat: &[bool], scratch: &mut Vec<f32>) -> u8 {
        let Some((view, quad)) = self.quad_shading() else { return 0 };
        let (kept, helpers) = view.shade(quad, pending, lanes, plane, flat, scratch);
        #[cfg(test)]
        count_quads(1, helpers, lanes);
        #[cfg(not(test))]
        let _ = helpers;
        kept
    }

    /// What shading its quads reads (shared), and its quad's registers:
    /// None when it does not run quads.
    pub(super) fn quad_shading(&mut self) -> Option<(QuadShading<'_>, &mut dxbc::Quad)> {
        let FragmentProgram { linked, quad, straight, inputs, constants, sampler_units, units, textures, height, derivatives, .. } = self;
        let (fs, quad) = (linked.fragment.as_ref()?, quad.as_mut()?);
        #[cfg(test)]
        let plain = !NO_PLAIN.with(core::cell::Cell::get);
        #[cfg(not(test))]
        let plain = true;
        let straight = straight.as_ref();
        Some((QuadShading { shader: &fs.shader, straight, inputs, constants, sampler_units, units, textures, height: *height, derivatives: *derivatives, plain }, quad))
    }
}

/// Tests: `QUADS` counts a quad's run (`helpers`: its pixels outside the
/// primitive ran as helper lanes).
#[cfg(test)]
pub(super) fn count_quads(quads: u32, helpers: bool, lanes: [u32; 4]) {
    let pixels = lanes.iter().filter(|&&i| i != u32::MAX).count() as u32;
    QUADS.with(|n| {
        let (q, helper_lanes, pixel_lanes) = n.get();
        n.set((q + quads, helper_lanes + if helpers { 4 - pixels } else { 0 }, pixel_lanes + pixels));
    });
}

/// What a fragment program's quads read, all of it shared: the shader,
/// where its inputs come from, its uniforms and textures. A draw shaded
/// in bands of rows on several processors (#2140) gives each band its
/// own quad registers and shades with this from every band (it holds
/// nothing a thread owns: the program's `Rc` stays with the caller).
pub(super) struct QuadShading<'a> {
    shader: &'a dxbc::Shader,
    straight: Option<&'a dxbc::Straight>,
    inputs: &'a [(usize, Source)],
    constants: &'a [[u32; 4]],
    sampler_units: &'a [u32],
    units: &'a [u32; 16],
    textures: &'a HashMap<u32, Texture>,
    height: u32,
    derivatives: bool,
    /// Plain textures sampled directly (`Bound::with_plain`); decided on
    /// the thread the draw came from (tests turn it off there).
    plain: bool,
}

impl<'a> QuadShading<'a> {
    /// Lane `l`'s colour and depth of the last `shade` with `quad`.
    pub(super) fn lane(quad: &dxbc::Quad, l: usize) -> ([f32; 4], Option<f32>) {
        (floats(quad.outputs[l].first().copied().unwrap_or([0; 4])), quad.depth[l])
    }

    /// `FragmentProgram::shade_quad` in `quad`'s registers: the lanes
    /// kept, and whether the quad's other pixels ran as helpers.
    pub(super) fn shade(&self, quad: &mut dxbc::Quad, pending: &raster::quads::Quads, lanes: [u32; 4], plane: Option<&raster::Plane>, flat: &[bool], scratch: &mut Vec<f32>) -> (u8, bool) {
        self.shade_with(&self.bound(), quad, pending, lanes, plane, flat, scratch)
    }

    /// Whether a quad's pixels outside the triangle run as helpers: only
    /// then is the triangle's plane read.
    pub(super) fn takes_derivatives(&self) -> bool {
        self.derivatives
    }

    /// What its quads sample and read, resolved once for many quads (a
    /// band's: the textures by name and the plain ones' texels).
    pub(super) fn bound(&self) -> Bound<'a> {
        Bound::new(self.constants, self.textures, self.units, self.sampler_units).with_plain(self.plain)
    }

    /// `shade` with what `bound` resolved (from this, for this draw).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn shade_with(&self, bound: &Bound, quad: &mut dxbc::Quad, pending: &raster::quads::Quads, lanes: [u32; 4], plane: Option<&raster::Plane>, flat: &[bool], scratch: &mut Vec<f32>) -> (u8, bool) {
        let QuadShading { shader, straight, inputs, height, derivatives, .. } = *self;
        let Some(&first) = lanes.iter().find(|&&i| i != u32::MAX) else { return (0, false) };
        let first = pending.whole(first);
        let (x0, y0) = (first.x & !1, first.y & !1);
        let helpers = plane.filter(|_| derivatives);
        let mut pixels = 0u8;
        for l in 0..4 {
            let lane = &mut quad.inputs[l];
            let mut fill = |f: &raster::Fragment| {
                for (reg, source) in inputs.iter() {
                    if let Some(input) = lane.get_mut(*reg) {
                        *input = core::array::from_fn(|c| input_value(*source, f, height, c));
                    }
                }
            };
            if lanes[l] != u32::MAX {
                pixels |= 1 << l;
                fill(&pending.whole(lanes[l]));
            } else if let Some(plane) = helpers {
                // A helper: the quad's pixel outside the triangle, its
                // values where the triangle's plane puts them.
                let (x, y) = (x0 + (l as i32 & 1), y0 + (l as i32 >> 1));
                plane.values_at(x, y, flat, &[], first.values, scratch);
                fill(&raster::Fragment { x, y, values: scratch, ..first });
            }
        }
        let lanes4 = dxbc::Lanes4 { pixels, derivatives: helpers.is_some() };
        let ran = match straight {
            Some(straight) => dxbc::execute_straight(shader, straight, quad, bound, lanes4),
            None => dxbc::execute_quad(shader, quad, bound, lanes4),
        };
        if ran.is_err() {
            return (0, helpers.is_some());
        }
        (pixels & !quad.discarded, helpers.is_some())
    }
}

impl FragmentProgram {
    /// Lane `l`'s results of the last `shade_quad`: its colour and depth
    /// (and its outputs for `output`).
    pub(super) fn lane(&mut self, l: usize) -> ([f32; 4], Option<f32>) {
        let Some(quad) = self.quad.as_ref() else { return ([0.0; 4], None) };
        for (o, v) in self.invocation.outputs.iter_mut().zip(&quad.outputs[l]) {
            *o = *v;
        }
        QuadShading::lane(quad, l)
    }

    /// Shade a fragment: its colour and depth, or None (discarded).
    pub(super) fn shade(&mut self, f: &raster::Fragment) -> Option<([f32; 4], Option<f32>)> {
        let FragmentProgram { linked, invocation, inputs, constants, sampler_units, units, textures, height, affine, scratch, .. } = self;
        let fs = linked.fragment.as_ref()?;
        let bound = Bound::new(constants, textures, units, sampler_units);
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
            "gl_SecondaryColor" => VertexSource::SecondaryColor,
            "gl_Normal" => VertexSource::Normal,
            "gl_VertexID" => VertexSource::VertexId,
            "gl_InstanceID" => VertexSource::InstanceId,
            "gl_FogCoord" => VertexSource::FogCoord,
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
        VertexSource::SecondaryColor => bits([v.fixed.secondary[0], v.fixed.secondary[1], v.fixed.secondary[2], 1.0]),
        VertexSource::Normal => bits([v.fixed.normal[0], v.fixed.normal[1], v.fixed.normal[2], 0.0]),
        VertexSource::TexCoord(0) => bits(v.fixed.texcoord),
        VertexSource::TexCoord(n) => bits(v.fixed.multi.get(n - 1).copied().unwrap_or(NO_TEXCOORD)),
        VertexSource::FogCoord => bits([v.fixed.fog, 0.0, 0.0, 0.0]),
        VertexSource::Generic(l) => v.generic.get(l).copied().unwrap_or([0, 0, 0, 1.0f32.to_bits()]),
        VertexSource::VertexId => [v.id; 4],
        VertexSource::InstanceId => [v.instance; 4],
        VertexSource::Zero => [0; 4],
    }
}

/// The built-in colour outputs of a vertex shader: flat under
/// glShadeModel(GL_FLAT), as the fixed function's colours are.
fn is_builtin_colour(name: &str) -> bool {
    matches!(name, "gl_FrontColor" | "gl_BackColor" | "gl_FrontSecondaryColor" | "gl_BackSecondaryColor")
}

/// GL_VERTEX_PROGRAM_TWO_SIDE (`two_side`) for a vertex shader's
/// values (`clip::Extras`): whether back-facing polygons take back
/// colours, and where they are. Into a fragment shader every output
/// goes at its register, so gl_BackColor's over gl_FrontColor's and
/// gl_BackSecondaryColor's over gl_FrontSecondaryColor's, for the ones
/// the shader writes; into the fixed function its back colour last
/// (the fixed function's own layout).
fn program_back_colours(vs: &StageCode, fragment_shader: bool, two_side: bool) -> (bool, Vec<(usize, usize)>) {
    if !two_side {
        return (false, Vec::new());
    }
    if !fragment_shader {
        return (true, Vec::new());
    }
    let find = |name: &str| vs.outputs.iter().find(|o| o.name == name).map(|o| o.reg as usize * 4);
    let pairs: Vec<(usize, usize)> = [("gl_FrontColor", "gl_BackColor"), ("gl_FrontSecondaryColor", "gl_BackSecondaryColor")]
        .iter()
        .filter_map(|(front, back)| Some((find(front)?, find(back)?)))
        .collect();
    (!pairs.is_empty(), pairs)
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
                    ("gl_FrontSecondaryColor", 0) => Source::Values(super::fixed_draw::SECONDARY_VALUE),
                    ("gl_TexCoord", unit) if unit < super::fixed::UNITS => Source::Values(super::fixed_draw::texcoord_value(unit)),
                    ("gl_FogFragCoord", 0) => Source::Values(super::fixed_draw::FOG_VALUE),
                    _ => Source::Zero,
                },
            };
            out.push((input.reg as usize + r, source));
        }
    }
    out
}
