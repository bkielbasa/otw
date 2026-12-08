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
    fixed::UNITS,
    glsl::{Linked, StageCode, Type},
    objects::MAX_ATTRIBS,
};
use crate::win32::{
    d3d11::dxbc::{self, affine::Affine, Bindings, Invocation, Lod},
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
    /// Its samples need derivatives: the quad's neighbours run first.
    derivatives: bool,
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

    fn sample(&self, texture: u32, _sampler: u32, coord: [f32; 4], lod: Lod, compare: Option<f32>, offset: [i32; 3]) -> [f32; 4] {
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

    fn load(&self, texture: u32, coord: [i32; 4], _offset: [i32; 3]) -> [u32; 4] {
        let Some(t) = self.texture(texture) else { return [0; 4] };
        t.fetch(coord[0], coord[1], coord[2], coord[3].max(0) as usize).unwrap_or([0; 4])
    }

    fn resinfo(&self, texture: u32, mip: u32) -> [f32; 4] {
        let Some(t) = self.texture(texture) else { return [0.0; 4] };
        t.size_of(mip as usize)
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
                    let bound = Bound { constants: &constants, textures: &textures, units: &units, sampler_units: &sampler_units };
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
                            let tex = |unit: usize| find("gl_TexCoord").map_or(NO_TEXCOORD, |r| floats(inv.outputs.get(r + unit).copied().unwrap_or([0; 4])));
                            let fog = find("gl_FogFragCoord").map_or(0.0, |r| floats(inv.outputs[r])[0]);
                            values = color.iter().chain(tex(0).iter()).copied().collect();
                            values.push(fog);
                            for unit in 1..UNITS {
                                values.extend_from_slice(&tex(unit));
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
        if linked.fragment.is_none() {
            flat.clear();
        }
        // The fragment stage.
        let fragment = linked.fragment.as_ref().map(|fs| {
            let inputs = fragment_sources(fs, linked.vertex.as_ref());
            // A program that only mixes its texels by constants (VLC's
            // YUV to RGB): shaded by its affine forms, not interpreted.
            let mut affine = if fast_path() && !self.interpret {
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
            FragmentProgram {
                derivatives,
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
        });
        let mut setup = self.setup_public();
        setup.flat = flat;
        let program = fragment.map(Box::new);
        self.begin_pass(mode, transformed, sizes, setup, program)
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
        let bound = Bound { constants, textures, units, sampler_units };
        let mut recorded = [Vec::new(), Vec::new()];
        for (slot, (x, y)) in recorded.iter_mut().zip([(f.x ^ 1, f.y), (f.x, f.y ^ 1)]) {
            plane.values_at(x, y, flat, &[], f.values, scratch);
            let neighbour = raster::Fragment { x, y, z: f.z, inv_w: f.inv_w, front: f.front, values: scratch };
            for (reg, source) in inputs.iter() {
                let Some(input) = invocation.inputs.get_mut(*reg) else { continue };
                *input = core::array::from_fn(|c| input_value(*source, &neighbour, *height, c));
            }
            invocation.record_derivatives();
            let _ = dxbc::execute(&fs.shader, invocation, &bound);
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
