//! OpenGL's objects past 1.1: buffer objects (1.5), shader and program
//! objects with their uniforms and attribute locations (2.0), vertex
//! array objects, renderbuffers and framebuffer objects (3.0).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{collections::HashMap, rc::Rc};

use super::glsl::{self, Base, Linked, StageKind, Type};

pub const GL_FRAGMENT_SHADER: u32 = 0x8B30;
pub const GL_VERTEX_SHADER: u32 = 0x8B31;
pub const GL_GEOMETRY_SHADER: u32 = 0x8DD9;

#[derive(Clone, Debug, Default)]
pub struct Buffer {
    pub data: Vec<u8>,
    pub usage: u32,
    /// Mapped: (guest address, offset, length, written back on unmap).
    pub mapped: Option<(u32, u32, u32, bool)>,
}

/// One vertex attribute array (glVertexAttribPointer).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Attrib {
    pub enabled: bool,
    pub size: u32,
    pub kind: u32,
    pub normalized: bool,
    /// glVertexAttribIPointer: integers as they are.
    pub integer: bool,
    pub stride: u32,
    /// A guest address (whole: a 64-bit program's array may be above
    /// 4 GiB, #2226), or an offset into `buffer`.
    pub pointer: u64,
    pub buffer: u32,
    pub divisor: u32,
}

impl Attrib {
    /// Bytes from one element to the next.
    pub fn step(&self) -> u32 {
        if self.stride != 0 {
            self.stride
        } else {
            self.element_size()
        }
    }

    pub fn components(&self) -> u32 {
        if self.size == 0x80E1 {
            4
        } else {
            self.size.clamp(1, 4)
        }
    }

    pub fn element_size(&self) -> u32 {
        match self.kind {
            0x8368 | 0x8D9F => 4, // UNSIGNED_INT_2_10_10_10_REV, INT_2_10_10_10_REV
            _ => self.components() * type_size(self.kind),
        }
    }
}

pub const MAX_ATTRIBS: usize = 16;

#[derive(Clone, Debug, Default)]
pub struct VertexArray {
    pub attribs: [Attrib; MAX_ATTRIBS],
    pub element_buffer: u32,
}

#[derive(Clone, Debug, Default)]
pub struct ShaderObject {
    pub kind: u32,
    pub source: String,
    pub compiled: Option<glsl::Unit>,
    pub status: bool,
    pub log: String,
    pub delete_pending: bool,
}

impl ShaderObject {
    pub fn stage(&self) -> StageKind {
        match self.kind {
            GL_VERTEX_SHADER => StageKind::Vertex,
            GL_GEOMETRY_SHADER => StageKind::Geometry,
            _ => StageKind::Fragment,
        }
    }

    pub fn compile(&mut self) {
        let unit = glsl::compile(self.stage(), &self.source);
        self.compiled_as(unit);
    }

    /// Take the outcome of compiling its source (`glsl::compile`).
    pub fn compiled_as(&mut self, unit: Result<glsl::Unit, String>) {
        match unit {
            Ok(unit) => {
                self.compiled = Some(unit);
                self.status = true;
                self.log.clear();
            }
            Err(e) => {
                self.compiled = None;
                self.status = false;
                self.log = format!("ERROR: 0:{e}\n");
            }
        }
    }
}

/// What a uniform location names.
#[derive(Clone, Debug, PartialEq)]
pub enum Slot {
    /// Registers in cb0 from `reg`, of a scalar, vector or matrix type.
    Register(u32, Type),
    /// A sampler's t#/s# slot.
    Sampler(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Location {
    /// The name glGetUniformLocation takes (`a[2]`, `s.f`).
    pub name: String,
    pub slot: Slot,
}

/// An active uniform (glGetActiveUniform): name (arrays with `[0]`),
/// type, number of elements, first location.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveUniform {
    pub name: String,
    pub ty: Type,
    pub size: u32,
    pub location: u32,
}

#[derive(Clone, Debug, Default)]
pub struct ProgramObject {
    pub shaders: Vec<u32>,
    pub attrib_bindings: HashMap<String, u32>,
    pub frag_bindings: HashMap<String, u32>,
    pub linked: Option<Rc<Linked>>,
    pub status: bool,
    pub validated: bool,
    pub log: String,
    /// cb0, as the program's uniforms set it.
    pub constants: Vec<[u32; 4]>,
    /// The texture unit of each sampler slot.
    pub sampler_units: Vec<u32>,
    pub locations: Vec<Location>,
    pub active: Vec<ActiveUniform>,
    /// Active attributes: name, type, location.
    pub attributes: Vec<(String, Type, u32)>,
    /// Each uniform block's binding point.
    pub block_bindings: Vec<u32>,
    pub delete_pending: bool,
}

impl ProgramObject {
    /// glLinkProgram with its shaders' compiled units.
    pub fn link(&mut self, units: &[(StageKind, Option<glsl::Unit>)]) {
        self.status = false;
        self.linked = None;
        let pick = |stage: StageKind| -> Result<Option<&glsl::Unit>, String> {
            let mut found = None;
            for (s, unit) in units.iter().filter(|(s, _)| *s == stage) {
                let _ = s;
                match unit {
                    Some(u) => found = Some(u),
                    None => return Err("a shader attached is not compiled".into()),
                }
            }
            Ok(found)
        };
        let result = (|| {
            let vs = pick(StageKind::Vertex)?;
            let fs = pick(StageKind::Fragment)?;
            let gs = pick(StageKind::Geometry)?;
            if vs.is_none() && fs.is_none() {
                return Err("no shaders attached".to_string());
            }
            glsl::link_stages(vs, gs, fs, &self.frag_bindings)
        })();
        match result {
            Ok(linked) => {
                self.log.clear();
                self.setup(linked);
                self.status = true;
            }
            Err(e) => self.log = format!("ERROR: {e}\n"),
        }
    }

    fn setup(&mut self, linked: Linked) {
        let layout = &linked.layout;
        self.constants = vec![[0; 4]; layout.registers as usize];
        for u in &layout.uniforms {
            if let Some(default) = &u.default {
                for (i, r) in default.iter().enumerate() {
                    if let Some(slot) = self.constants.get_mut(u.reg as usize + i) {
                        *slot = *r;
                    }
                }
            }
        }
        self.sampler_units = vec![0; layout.sampler_slots as usize];
        self.locations.clear();
        self.active.clear();
        for u in layout.uniforms.iter().filter(|u| !u.builtin && u.block.is_none()) {
            let mut leaves = Vec::new();
            leaf_uniforms(&u.name, &u.ty, u.reg, &mut leaves);
            for (name, ty, reg, size) in leaves {
                let first = self.locations.len() as u32;
                let regs = ty.regs();
                for i in 0..size {
                    let element = if size > 1 || name.ends_with(']') { format!("{name}[{i}]") } else { name.clone() };
                    self.locations.push(Location { name: element, slot: Slot::Register(reg + i * regs, ty.clone()) });
                }
                let shown = if size > 1 { format!("{name}[0]") } else { name };
                self.active.push(ActiveUniform { name: shown, ty, size, location: first });
            }
        }
        for s in &layout.samplers {
            let first = self.locations.len() as u32;
            for i in 0..s.count {
                let name = if s.count > 1 { format!("{}[{i}]", s.name) } else { s.name.clone() };
                self.locations.push(Location { name, slot: Slot::Sampler(s.index + i) });
            }
            let ty = Type::Sampler(s.kind);
            let shown = if s.count > 1 { format!("{}[0]", s.name) } else { s.name.clone() };
            self.active.push(ActiveUniform { name: shown, ty, size: s.count, location: first });
        }
        // Samplers given a binding in the shader start on that unit.
        self.block_bindings = layout.blocks.iter().map(|b| b.binding.unwrap_or(0)).collect();
        // Attribute locations: the shader's, glBindAttribLocation's, then
        // the lowest free.
        self.attributes.clear();
        if let Some(vs) = &linked.vertex {
            let mut used: Vec<u32> = Vec::new();
            let mut pending = Vec::new();
            for input in vs.inputs.iter().filter(|i| !i.name.starts_with("gl_")) {
                let fixed = input.location.or_else(|| self.attrib_bindings.get(&input.name).copied());
                match fixed {
                    Some(l) => {
                        used.extend(l..l + input.ty.regs().max(1));
                        self.attributes.push((input.name.clone(), input.ty.clone(), l));
                    }
                    None => pending.push(input.clone()),
                }
            }
            for input in pending {
                let n = input.ty.regs().max(1);
                let mut l = 0;
                while (l..l + n).any(|x| used.contains(&x)) {
                    l += 1;
                }
                used.extend(l..l + n);
                self.attributes.push((input.name.clone(), input.ty.clone(), l));
            }
        }
        self.linked = Some(Rc::new(linked));
    }

    pub fn uniform_location(&self, name: &str) -> i32 {
        if !self.status {
            return -1;
        }
        let find = |n: &str| self.locations.iter().position(|l| l.name == n);
        let found = find(name).or_else(|| find(&format!("{name}[0]")));
        found.map_or(-1, |i| i as i32)
    }

    pub fn attrib_location(&self, name: &str) -> i32 {
        self.attributes.iter().find(|(n, _, _)| n == name).map_or(-1, |(_, _, l)| *l as i32)
    }

    /// glUniform*: `values` as raw bits of `kind` (`f` floats, `i` ints,
    /// `u` unsigned), `n` components per element, `count` elements.
    /// False when the location does not take them.
    pub fn set_uniform(&mut self, location: i32, n: u32, kind: char, count: u32, values: &[u32]) -> bool {
        if location == -1 {
            return true;
        }
        let Some(first) = usize::try_from(location).ok().filter(|l| *l < self.locations.len()) else {
            return false;
        };
        for element in 0..count as usize {
            let Some(loc) = self.locations.get(first + element) else { break };
            let v = &values[(element * n as usize).min(values.len())..];
            match loc.slot.clone() {
                Slot::Sampler(slot) => {
                    if kind != 'i' || n != 1 {
                        return false;
                    }
                    if let Some(unit) = self.sampler_units.get_mut(slot as usize) {
                        *unit = v.first().copied().unwrap_or(0);
                    }
                }
                Slot::Register(reg, ty) => {
                    let Type::Vec(base, size) = ty else { return false };
                    if u32::from(size) != n {
                        return false;
                    }
                    let Some(r) = self.constants.get_mut(reg as usize) else { return false };
                    for c in 0..n as usize {
                        let raw = v.get(c).copied().unwrap_or(0);
                        r[c] = convert_bits(raw, kind, base);
                    }
                }
            }
        }
        true
    }

    /// glUniformMatrix*: `columns` x `rows` floats per matrix.
    pub fn set_matrix(&mut self, location: i32, columns: u32, rows: u32, count: u32, transpose: bool, values: &[f32]) -> bool {
        if location == -1 {
            return true;
        }
        let Some(first) = usize::try_from(location).ok().filter(|l| *l < self.locations.len()) else {
            return false;
        };
        let per = (columns * rows) as usize;
        for element in 0..count as usize {
            let Some(loc) = self.locations.get(first + element) else { break };
            let Slot::Register(reg, Type::Mat(c, r)) = loc.slot.clone() else { return false };
            if u32::from(c) != columns || u32::from(r) != rows {
                return false;
            }
            let m = &values[(element * per).min(values.len())..];
            for col in 0..columns as usize {
                let Some(register) = self.constants.get_mut(reg as usize + col) else { return false };
                for row in 0..rows as usize {
                    let at = if transpose { row * columns as usize + col } else { col * rows as usize + row };
                    register[row] = m.get(at).copied().unwrap_or(0.0).to_bits();
                }
            }
        }
        true
    }

    /// glGetUniform*: the location's values as floats (and its base).
    pub fn get_uniform(&self, location: i32) -> Option<(Vec<f64>, Base)> {
        let loc = self.locations.get(usize::try_from(location).ok()?)?;
        Some(match &loc.slot {
            Slot::Sampler(slot) => (vec![f64::from(self.sampler_units.get(*slot as usize).copied().unwrap_or(0))], Base::Int),
            Slot::Register(reg, ty) => {
                let base = ty.base().unwrap_or(Base::Float);
                let mut out = Vec::new();
                for (offset, n, _) in ty.leaves() {
                    let r = self.constants.get((*reg + offset) as usize).copied().unwrap_or([0; 4]);
                    for c in 0..usize::from(n) {
                        out.push(match base {
                            Base::Float => f64::from(f32::from_bits(r[c])),
                            Base::Int => f64::from(r[c] as i32),
                            Base::Uint => f64::from(r[c]),
                            Base::Bool => f64::from(u8::from(r[c] != 0)),
                        });
                    }
                }
                (out, base)
            }
        })
    }
}

/// A value of glUniform's kind stored as the uniform's base.
fn convert_bits(raw: u32, kind: char, base: Base) -> u32 {
    let as_float = match kind {
        'f' => f32::from_bits(raw),
        'i' => raw as i32 as f32,
        _ => raw as f32,
    };
    match base {
        Base::Float => as_float.to_bits(),
        Base::Bool => {
            if (kind == 'f' && as_float != 0.0) || (kind != 'f' && raw != 0) {
                u32::MAX
            } else {
                0
            }
        }
        Base::Int | Base::Uint => {
            if kind == 'f' {
                as_float as i32 as u32
            } else {
                raw
            }
        }
    }
}

/// The uniforms a program's users see: structs split into fields, arrays
/// of structs into elements: (name, leaf type, register, elements).
fn leaf_uniforms(name: &str, ty: &Type, reg: u32, out: &mut Vec<(String, Type, u32, u32)>) {
    match ty {
        Type::Struct(s) => {
            let mut r = reg;
            for (field, t) in &s.fields {
                leaf_uniforms(&format!("{name}.{field}"), t, r, out);
                r += t.regs();
            }
        }
        Type::Array(t, n) => match **t {
            Type::Struct(_) | Type::Array(..) => {
                for i in 0..*n {
                    leaf_uniforms(&format!("{name}[{i}]"), t, reg + i * t.regs(), out);
                }
            }
            _ => out.push((name.to_string(), (**t).clone(), reg, *n)),
        },
        Type::Sampler(_) | Type::Void => {}
        _ => out.push((name.to_string(), ty.clone(), reg, 1)),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Attachment {
    #[default]
    None,
    /// A texture's level.
    Texture(u32, u32),
    Renderbuffer(u32),
    /// One layer of a texture's level: a cube map's face, an array's
    /// layer, a 3D texture's slice (name, level, layer).
    Layer(u32, u32, u32),
}

impl Attachment {
    /// The texture, level and layer it is of, if a texture's.
    pub fn texture(self) -> Option<(u32, u32, u32)> {
        match self {
            Attachment::Texture(t, l) => Some((t, l, 0)),
            Attachment::Layer(t, l, layer) => Some((t, l, layer)),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Renderbuffer {
    pub format: u32,
    pub width: u32,
    pub height: u32,
    /// 0xAARRGGBB, top row first (as the context's framebuffer).
    pub color: Vec<u32>,
    pub depth: Vec<f32>,
    pub stencil: Vec<u8>,
    /// glRenderbufferStorageMultisample's samples (0 or 1: one), and
    /// samples 1 on of its colour, depth or stencil, each as long as
    /// `color`, `depth` or `stencil` (same order).
    pub samples: u32,
    pub sample_color: Vec<u32>,
    pub sample_depth: Vec<f32>,
    pub sample_stencil: Vec<u8>,
}

impl Renderbuffer {
    pub fn is_depth(&self) -> bool {
        is_depth_format(self.format)
    }
}

/// A query object: its target and result (glGetQueryObject).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Query {
    pub target: u32,
    pub result: u64,
    /// Begun and not ended.
    pub active: bool,
    /// When a time query began (nanoseconds).
    pub started: u64,
}

/// Formats with a stencil part.
pub fn has_stencil(format: u32) -> bool {
    matches!(format, 0x88F0 | 0x8CAD | 0x8D48 | 0x84F9 | 0x1901)
}

pub fn is_depth_format(format: u32) -> bool {
    matches!(format, 0x1902 | 0x81A5 | 0x81A6 | 0x81A7 | 0x8CAC | 0x84F9 | 0x88F0 | 0x8CAD)
}

#[derive(Clone, Debug, Default)]
pub struct Framebuffer {
    pub color: [Attachment; 8],
    pub depth: Attachment,
    pub stencil: Attachment,
    /// glDrawBuffers: the attachment each fragment output goes to
    /// (GL_COLOR_ATTACHMENTn, GL_NONE); empty: attachment 0 alone.
    pub draw_buffers: Vec<u32>,
    /// glReadBuffer (0: GL_COLOR_ATTACHMENT0).
    pub read_buffer: u32,
}

/// All of a context's objects (shared by contexts wglShareLists joins
/// only in that each has its own: sharing is left out).
#[derive(Clone, Debug, Default)]
pub struct Objects {
    pub buffers: HashMap<u32, Buffer>,
    pub vertex_arrays: HashMap<u32, VertexArray>,
    pub shaders: HashMap<u32, ShaderObject>,
    pub programs: HashMap<u32, ProgramObject>,
    pub renderbuffers: HashMap<u32, Renderbuffer>,
    pub framebuffers: HashMap<u32, Framebuffer>,
    /// Sampler objects (glGenSamplers) and queries (glGenQueries).
    pub samplers: HashMap<u32, super::textures::SamplerParams>,
    pub queries: HashMap<u32, Query>,
    /// The buffer glTexBuffer attached to each buffer texture, by the
    /// texture's name (`texbuffer`).
    pub texture_buffers: HashMap<u32, super::texbuffer::Attached>,
    pub next_sampler: u32,
    pub next_query: u32,
    /// The last GL_TIMESTAMP handed out.
    pub next_query_time: u64,
    /// The last name handed out of each kind (shaders and programs share
    /// one space).
    pub next_buffer: u32,
    pub next_vertex_array: u32,
    pub next_shader: u32,
    pub next_renderbuffer: u32,
    pub next_framebuffer: u32,
}

pub fn type_size(kind: u32) -> u32 {
    match kind {
        0x1400 | 0x1401 => 1,          // BYTE, UNSIGNED_BYTE
        0x1402 | 0x1403 | 0x140B => 2, // SHORT, UNSIGNED_SHORT, HALF_FLOAT
        0x140A => 8,                   // DOUBLE
        _ => 4,
    }
}

/// One attribute element from `bytes` at `at`: four components' raw bits
/// (floats, or integers for an integer attribute), missing ones 0, 0, 0, 1.
pub fn decode_attrib(bytes: &[u8], at: usize, a: &Attrib) -> [u32; 4] {
    let n = a.components() as usize;
    let size = type_size(a.kind) as usize;
    let b = |i: usize| bytes.get(at + i).copied().unwrap_or(0);
    let one = if a.integer { 1 } else { 1.0f32.to_bits() };
    let mut out = [0, 0, 0, one];
    if matches!(a.kind, 0x8368 | 0x8D9F) {
        // 2_10_10_10_REV: x in the low bits.
        let v = u32::from_le_bytes([b(0), b(1), b(2), b(3)]);
        let signed = a.kind == 0x8D9F;
        for (c, (shift, bits)) in [(0, 10), (10, 10), (20, 10), (30, 2)].iter().enumerate().take(n) {
            let raw = (v >> shift) & ((1 << bits) - 1);
            let value = if signed {
                let s = ((raw << (32 - bits)) as i32) >> (32 - bits);
                if a.normalized { (s as f32 / ((1 << (bits - 1)) - 1) as f32).max(-1.0) } else { s as f32 }
            } else if a.normalized {
                raw as f32 / ((1u32 << bits) - 1) as f32
            } else {
                raw as f32
            };
            out[c] = value.to_bits();
        }
        return out;
    }
    for (c, slot) in out.iter_mut().enumerate().take(n) {
        let o = c * size;
        let (value, scale, int): (f64, f64, i64) = match a.kind {
            0x1400 => (b(o) as i8 as f64, 127.0, b(o) as i8 as i64),
            0x1401 => (b(o) as f64, 255.0, b(o) as i64),
            0x1402 => {
                let v = i16::from_le_bytes([b(o), b(o + 1)]);
                (v as f64, 32767.0, v as i64)
            }
            0x1403 => {
                let v = u16::from_le_bytes([b(o), b(o + 1)]);
                (v as f64, 65535.0, v as i64)
            }
            0x1404 => {
                let v = i32::from_le_bytes([b(o), b(o + 1), b(o + 2), b(o + 3)]);
                (v as f64, 2_147_483_647.0, v as i64)
            }
            0x1405 => {
                let v = u32::from_le_bytes([b(o), b(o + 1), b(o + 2), b(o + 3)]);
                (v as f64, 4_294_967_295.0, v as i64)
            }
            0x140A => {
                let v = f64::from_le_bytes([b(o), b(o + 1), b(o + 2), b(o + 3), b(o + 4), b(o + 5), b(o + 6), b(o + 7)]);
                (v, 1.0, v as i64)
            }
            0x140B => {
                let v = half(u16::from_le_bytes([b(o), b(o + 1)]));
                (v as f64, 1.0, v as i64)
            }
            _ => {
                let v = f32::from_le_bytes([b(o), b(o + 1), b(o + 2), b(o + 3)]);
                (v as f64, 1.0, v as i64)
            }
        };
        *slot = if a.integer {
            int as u32
        } else if a.normalized && !matches!(a.kind, 0x1406 | 0x140A | 0x140B) {
            ((value / scale).max(-1.0) as f32).to_bits()
        } else {
            (value as f32).to_bits()
        };
    }
    if a.size == 0x80E1 {
        // GL_BGRA: the bytes are blue, green, red, alpha.
        out.swap(0, 2);
    }
    out
}

/// A half float's value.
pub fn half(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((h >> 10) & 0x1F);
    let mantissa = f32::from(h & 0x3FF);
    sign * match exponent {
        0 => mantissa * (2.0f32).powi(-24),
        31 => {
            if mantissa == 0.0 {
                f32::INFINITY
            } else {
                f32::NAN
            }
        }
        e => (1.0 + mantissa / 1024.0) * (2.0f32).powi(e - 15),
    }
}
