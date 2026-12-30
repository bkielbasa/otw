//! GLSL translated into the program form the shader interpreter of
//! `d3d11::dxbc` runs (its decoded instructions and operands), so OpenGL's
//! shaders and Direct3D's share one execution core.
//!
//! Values live in registers as the interpreter has them: temporaries
//! (r#) for variables and intermediate results, inputs (v#) for vertex
//! attributes and varyings, outputs (o#) for what a stage writes, the
//! constant buffer cb0 for uniforms (laid out once for both stages of a
//! program, `Layout`), and t#/s# for samplers. Types are checked as the
//! tree is walked. User functions become subroutines (`call`/`label`) with
//! their parameters and locals in registers of their own (GLSL has no
//! recursion), one copy for each set of samplers they are passed.
//! Dynamic indexing reads uniforms, inputs and outputs relatively and
//! selects among the registers of temporaries.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{collections::HashMap, rc::Rc};

use super::{
    parse::{Block, Expr, External, Field, Function, Qualifiers, Stmt, Storage, TypeName, VarDecl},
    types::{basic, std140, Base, SamplerKind, StructType, Type, BOOL, FLOAT, INT},
};
use crate::dxbc::{file, op, Instruction, Operand, Program, Relative, Shader, Stage};

type R<T> = Result<T, String>;

const TRUE: u32 = 0xFFFF_FFFF;
/// The most registers a variable may take: 64 Ki (a vec4 each).
const REGS_LARGEST: u32 = 1 << 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StageKind {
    Vertex,
    Fragment,
    /// Between the two (GLSL 1.50): `codegen::geometry`.
    Geometry,
}

mod geometry;

/// A stage's input or output: a vertex attribute, a varying, a fragment
/// output, by name, in registers from `reg`.
#[derive(Clone, Debug, PartialEq)]
pub struct Interface {
    pub name: String,
    pub ty: Type,
    pub reg: u32,
    pub flat: bool,
    /// `layout(location = n)`.
    pub location: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UniformEntry {
    pub name: String,
    pub ty: Type,
    /// First register in cb0.
    pub reg: u32,
    /// One of OpenGL's own (gl_ModelViewMatrix...), filled at each draw.
    pub builtin: bool,
    /// An initializer's value (`uniform float f = 1.0;`), by register.
    pub default: Option<Vec<[u32; 4]>>,
    /// The uniform block it belongs to.
    pub block: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SamplerEntry {
    pub name: String,
    pub kind: SamplerKind,
    /// The t#/s# slot of its first element.
    pub index: u32,
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlockEntry {
    pub name: String,
    pub binding: Option<u32>,
    /// Bytes (std140).
    pub size: u32,
    /// Byte offset in the buffer, register in cb0, components.
    pub map: Vec<(u32, u32, u8)>,
}

/// The uniforms of a program, shared by its stages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub uniforms: Vec<UniformEntry>,
    pub registers: u32,
    pub samplers: Vec<SamplerEntry>,
    pub sampler_slots: u32,
    pub blocks: Vec<BlockEntry>,
}

/// A translated stage.
#[derive(Clone, Debug)]
pub struct StageCode {
    pub stage: StageKind,
    pub shader: Shader,
    pub inputs: Vec<Interface>,
    pub outputs: Vec<Interface>,
    /// gl_FragColor (written to every draw buffer).
    pub broadcast: bool,
    pub writes_depth: bool,
    pub uses_discard: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Val {
    ty: Type,
    file: u8,
    reg: u32,
    /// A temporary whose .x is added to the register (relative).
    rel: Option<u32>,
    swz: [u8; 4],
    modifier: u8,
    imm: [u32; 4],
    sampler: u32,
}

const ID: [u8; 4] = [0, 1, 2, 3];

impl Val {
    fn at(ty: Type, file: u8, reg: u32) -> Val {
        Val { ty, file, reg, rel: None, swz: ID, modifier: 0, imm: [0; 4], sampler: 0 }
    }

    fn imm(ty: Type, imm: [u32; 4]) -> Val {
        Val { ty, file: file::IMMEDIATE32, reg: 0, rel: None, swz: ID, modifier: 0, imm, sampler: 0 }
    }

    fn float(v: f32) -> Val {
        Val::imm(FLOAT, [v.to_bits(); 4])
    }

    fn int(v: i32) -> Val {
        Val::imm(INT, [v as u32; 4])
    }

    fn is_imm(&self) -> bool {
        self.file == file::IMMEDIATE32
    }

    /// A part of an aggregate: `offset` registers in, of type `ty`.
    fn sub(&self, offset: u32, ty: Type) -> Val {
        let mut v = self.clone();
        v.reg += offset;
        v.ty = ty;
        v
    }

    /// Components `comps` (of the logical vector).
    fn swizzle(&self, comps: &[u8]) -> Val {
        let mut v = self.clone();
        let base = self.ty.base().unwrap_or(Base::Float);
        for (i, c) in comps.iter().enumerate() {
            v.swz[i] = self.swz[*c as usize & 3];
        }
        for i in comps.len()..4 {
            v.swz[i] = v.swz[comps.len().saturating_sub(1)];
        }
        v.ty = Type::Vec(base, comps.len() as u8);
        v
    }

    fn component(&self, c: u8) -> Val {
        self.swizzle(&[c])
    }

    /// A scalar as an n-vector of it.
    fn widen(&self, n: u8) -> Val {
        match self.ty {
            Type::Vec(b, 1) if n > 1 => {
                let mut v = self.clone();
                v.swz = [self.swz[0]; 4];
                v.ty = Type::Vec(b, n);
                v
            }
            _ => self.clone(),
        }
    }
}

/// Where an expression's value is, for reading or writing: a location, or
/// one of several chosen by an index at run time.
#[derive(Clone, Debug)]
enum Place {
    At(Val),
    Select(Val, Vec<Place>),
}

impl Place {
    fn ty(&self) -> Type {
        match self {
            Place::At(v) => v.ty.clone(),
            Place::Select(_, choices) => choices.first().map_or(Type::Void, Place::ty),
        }
    }
}

#[derive(Clone, Debug)]
struct Var {
    val: Val,
    writable: bool,
}

#[derive(Clone, Debug)]
struct Instance {
    func: usize,
    samplers: Vec<Option<u32>>,
    label: u32,
    params: Vec<Val>,
    ret: Option<Val>,
}

struct Gen<'a> {
    stage: StageKind,
    version: u32,
    layout: &'a mut Layout,
    frag_locations: &'a HashMap<String, u32>,
    program: Program,
    next_temp: u32,
    structs: HashMap<String, Rc<StructType>>,
    globals: HashMap<String, Var>,
    scopes: Vec<HashMap<String, Var>>,
    consts: HashMap<String, i64>,
    functions: Vec<Function>,
    instances: Vec<Instance>,
    ret: Option<Option<Val>>,
    inputs: Vec<Interface>,
    outputs: Vec<Interface>,
    next_input: u32,
    next_output: u32,
    broadcast: bool,
    writes_depth: bool,
    uses_discard: bool,
    /// A geometry shader's primitives.
    primitives: geometry::Primitives,
}

fn operand(file: u8, dims: u8, index: [u32; 3]) -> Operand {
    Operand { file, mask: 0xF, swizzle: ID, modifier: 0, dims, index, relative: [None; 3], value: [0; 4] }
}

fn null() -> Operand {
    let mut o = operand(file::NULL, 0, [0; 3]);
    o.mask = 0;
    o
}

fn mask(n: u8) -> u8 {
    (1u8 << n) - 1
}

/// A struct's or block's fields as types.
fn struct_type(name: &str, fields: Vec<(String, Type)>) -> Type {
    Type::Struct(Rc::new(StructType { name: name.into(), fields }))
}

/// The texel offset of `textureOffset`/`texelFetchOffset` (a constant
/// integer vector in GLSL), as the sample's immediate offset. One this
/// compiler did not fold to an immediate (a `const` vector variable is
/// kept in a temporary) is left at 0, as all offsets were before.
fn texel_offset(offset: Option<&Val>) -> [i8; 3] {
    let Some(v) = offset.filter(|v| v.is_imm() && v.modifier == 0 && matches!(v.ty, Type::Vec(Base::Int, 1..=3))) else {
        return [0; 3];
    };
    let n = v.ty.size() as usize;
    core::array::from_fn(|i| if i < n { (v.imm[v.swz[i] as usize & 3] as i32).clamp(-128, 127) as i8 } else { 0 })
}

impl<'a> Gen<'a> {
    // ── Emitting ─────────────────────────────────────────────────────

    fn emit_full(&mut self, opcode: u16, nonzero: bool, return_type: u8, ops: &[Operand]) -> usize {
        let first = self.program.operands.len() as u32;
        self.program.operands.extend_from_slice(ops);
        self.program.instructions.push(Instruction {
            opcode,
            saturate: false,
            nonzero,
            return_type,
            offset: [0; 3],
            first,
            count: ops.len() as u8,
            target: 0,
        });
        self.program.instructions.len() - 1
    }

    fn emit(&mut self, opcode: u16, ops: &[Operand]) {
        self.emit_full(opcode, false, 0, ops);
    }

    fn label_count(&self) -> u32 {
        self.instances.len() as u32
    }

    fn temp(&mut self, regs: u32) -> u32 {
        let r = self.next_temp;
        self.next_temp += regs.max(1);
        r
    }

    fn tmp(&mut self, ty: Type) -> Val {
        let r = self.temp(ty.regs());
        Val::at(ty, file::TEMP, r)
    }

    fn location(&self, v: &Val) -> Operand {
        let rel = v.rel.map(|r| Relative { file: file::TEMP, index: [r, 0], component: 0 });
        match v.file {
            file::CONSTANT_BUFFER => {
                let mut o = operand(file::CONSTANT_BUFFER, 2, [0, v.reg, 0]);
                o.relative[1] = rel;
                o
            }
            file::OUTPUT_DEPTH | file::NULL => operand(v.file, 0, [0; 3]),
            f => {
                let mut o = operand(f, 1, [v.reg, 0, 0]);
                o.relative[0] = rel;
                o
            }
        }
    }

    fn src(&self, v: &Val) -> Operand {
        if v.is_imm() {
            let mut o = operand(file::IMMEDIATE32, 0, [0; 3]);
            o.value = core::array::from_fn(|i| v.imm[v.swz[i] as usize & 3]);
            o.modifier = v.modifier;
            return o;
        }
        let mut o = self.location(v);
        o.swizzle = v.swz;
        o.modifier = v.modifier;
        o
    }

    fn dst(&self, v: &Val, m: u8) -> Operand {
        let mut o = self.location(v);
        o.mask = m;
        o
    }

    /// `opcode` into a new temporary of `ty` (one register).
    fn op(&mut self, opcode: u16, ty: Type, args: &[&Val]) -> Val {
        let t = self.tmp(ty.clone());
        let mut ops = vec![self.dst(&t, mask(ty.size().max(1)))];
        ops.extend(args.iter().map(|a| self.src(a)));
        self.emit(opcode, &ops);
        t
    }

    /// Two-result instructions (imul, udiv): one of the results.
    fn op2(&mut self, opcode: u16, ty: Type, first: bool, args: &[&Val]) -> Val {
        let t = self.tmp(ty.clone());
        let m = mask(ty.size().max(1));
        let mut ops = if first { vec![self.dst(&t, m), null()] } else { vec![null(), self.dst(&t, m)] };
        ops.extend(args.iter().map(|a| self.src(a)));
        self.emit(opcode, &ops);
        t
    }

    /// Copy a one-register value into `to`'s components (its swizzle says
    /// which, in order).
    fn mov_into(&mut self, to: &Val, from: &Val) {
        let n = to.ty.size().max(1) as usize;
        let mut m = 0u8;
        let mut swz = [from.swz[0]; 4];
        for i in 0..n {
            let c = to.swz[i] as usize & 3;
            m |= 1 << c;
            swz[c] = from.swz[i.min(3)];
        }
        let mut s = from.clone();
        s.swz = swz;
        let ops = [self.dst(to, m), self.src(&s)];
        self.emit(op::MOV, &ops);
    }

    fn copy(&mut self, to: &Val, from: &Val) {
        if to.ty.is_vector() {
            self.mov_into(to, from);
            return;
        }
        for (offset, n, base) in to.ty.leaves() {
            let t = to.sub(offset, Type::Vec(base, n));
            let f = from.sub(offset, Type::Vec(base, n));
            self.mov_into(&t, &f);
        }
    }

    // ── Places ───────────────────────────────────────────────────────

    fn read(&mut self, place: &Place) -> Val {
        match place {
            Place::At(v) => v.clone(),
            Place::Select(index, choices) => {
                let ty = place.ty();
                let out = self.tmp(ty);
                for (k, choice) in choices.clone().iter().enumerate() {
                    let hit = self.op(op::IEQ, BOOL, &[index, &Val::int(k as i32)]);
                    self.emit_full(op::IF, true, 0, &[self.src(&hit)]);
                    let v = self.read(choice);
                    self.copy(&out, &v);
                    self.emit(op::ENDIF, &[]);
                }
                out
            }
        }
    }

    fn write(&mut self, place: &Place, value: &Val) {
        match place {
            Place::At(to) => self.copy(to, value),
            Place::Select(index, choices) => {
                for (k, choice) in choices.iter().enumerate() {
                    let hit = self.op(op::IEQ, BOOL, &[index, &Val::int(k as i32)]);
                    self.emit_full(op::IF, true, 0, &[self.src(&hit)]);
                    self.write(choice, value);
                    self.emit(op::ENDIF, &[]);
                }
            }
        }
    }

    fn map_place(&mut self, place: Place, f: &mut dyn FnMut(&mut Self, Val) -> R<Place>) -> R<Place> {
        match place {
            Place::At(v) => f(self, v),
            Place::Select(index, choices) => {
                let mut out = Vec::with_capacity(choices.len());
                for c in choices {
                    out.push(self.map_place(c, f)?);
                }
                Ok(Place::Select(index, out))
            }
        }
    }

    fn lookup(&mut self, name: &str) -> R<Var> {
        for scope in self.scopes.iter().rev() {
            if let Some(v) = scope.get(name) {
                return Ok(v.clone());
            }
        }
        if let Some(v) = self.globals.get(name) {
            return Ok(v.clone());
        }
        if let Some(v) = self.builtin_variable(name)? {
            self.globals.insert(name.into(), v.clone());
            return Ok(v);
        }
        Err(format!("'{name}': undeclared identifier"))
    }

    fn place(&mut self, e: &Expr) -> R<Place> {
        match e {
            Expr::Ident(name) => Ok(Place::At(self.lookup(name)?.val)),
            Expr::Field(base, name) => {
                let base = self.place(base)?;
                let name = name.clone();
                self.map_place(base, &mut |g, v| g.field(v, &name).map(Place::At))
            }
            Expr::Index(base, index) => {
                let base = self.place(base)?;
                if let Some(k) = self.const_int(index) {
                    return self.map_place(base, &mut |_, v| Self::element(v, k).map(Place::At));
                }
                let i = self.rvalue(index)?;
                let i = self.convert(&i, Base::Int);
                let i = if i.is_imm() || i.file != file::TEMP || i.modifier != 0 || i.swz[0] != 0 {
                    self.op(op::MOV, INT, &[&i])
                } else {
                    i
                };
                self.map_place(base, &mut |g, v| g.dynamic_element(v, &i))
            }
            _ => Ok(Place::At(self.rvalue(e)?)),
        }
    }

    fn element(v: Val, k: i64) -> R<Val> {
        if k < 0 {
            return Err("negative index".into());
        }
        let k = k as u32;
        match v.ty.clone() {
            Type::Array(t, n) => {
                if k >= n {
                    return Err(format!("index {k} out of range of {}", v.ty.name()));
                }
                let mut e = v.sub(k * t.regs(), *t.clone());
                if let Type::Sampler(_) = *t {
                    e.sampler = v.sampler + k;
                }
                Ok(e)
            }
            Type::Mat(c, r) => {
                if k >= u32::from(c) {
                    return Err("matrix index out of range".into());
                }
                Ok(v.sub(k, Type::Vec(Base::Float, r)))
            }
            Type::Vec(_, n) if n > 1 => {
                if k >= u32::from(n) {
                    return Err("vector index out of range".into());
                }
                Ok(v.component(k as u8))
            }
            _ => Err(format!("{} cannot be indexed", v.ty.name())),
        }
    }

    fn dynamic_element(&mut self, v: Val, index: &Val) -> R<Place> {
        let (count, stride) = match &v.ty {
            Type::Array(t, n) => (*n, t.regs()),
            Type::Mat(c, _) => (u32::from(*c), 1),
            Type::Vec(_, n) if *n > 1 => (u32::from(*n), 0),
            _ => return Err(format!("{} cannot be indexed", v.ty.name())),
        };
        if v.ty.has_sampler() {
            return Err("samplers can only be indexed by constants".into());
        }
        // Registers read relatively; vector components and temporaries
        // are chosen among.
        if stride > 0 && matches!(v.file, file::CONSTANT_BUFFER | file::INPUT | file::OUTPUT) {
            let scaled = if stride == 1 {
                index.clone()
            } else {
                // imul has two destinations: low bits in the second.
                let t = self.tmp(INT);
                let ops = [null(), self.dst(&t, 1), self.src(index), self.src(&Val::int(stride as i32))];
                self.emit(op::IMUL, &ops);
                t
            };
            let rel = match v.rel {
                Some(r) => {
                    let t = self.op(op::IADD, INT, &[&Val::at(INT, file::TEMP, r), &scaled]);
                    t.reg
                }
                None => scaled.reg,
            };
            let mut e = Self::element(v, 0)?;
            e.rel = Some(rel);
            return Ok(Place::At(e));
        }
        let choices = (0..count).map(|k| Self::element(v.clone(), i64::from(k)).map(Place::At)).collect::<R<Vec<_>>>()?;
        Ok(Place::Select(index.clone(), choices))
    }

    fn field(&mut self, v: Val, name: &str) -> R<Val> {
        match v.ty.clone() {
            Type::Struct(s) => {
                let mut offset = 0;
                for (field, t) in &s.fields {
                    if field == name {
                        let mut f = v.sub(offset, t.clone());
                        if t.has_sampler() {
                            f.sampler = v.sampler;
                        }
                        return Ok(f);
                    }
                    offset += t.regs();
                }
                Err(format!("'{name}': no such field of {}", s.name))
            }
            Type::Vec(_, n) => {
                let comps = swizzle_components(name, n).ok_or_else(|| format!("'{name}': bad swizzle"))?;
                Ok(v.swizzle(&comps))
            }
            _ => Err(format!("'{name}': {} has no fields", v.ty.name())),
        }
    }

    fn writable(&mut self, e: &Expr) -> R<Place> {
        let mut root = e;
        while let Expr::Field(b, _) | Expr::Index(b, _) = root {
            root = b;
        }
        if let Expr::Ident(name) = root {
            if !self.lookup(name)?.writable {
                return Err(format!("'{name}': cannot be written"));
            }
        } else {
            return Err("assignment to something that is not a variable".into());
        }
        let p = self.place(e)?;
        // A swizzle written must not repeat a component.
        if let Place::At(v) = &p {
            if v.ty.is_vector() {
                let n = v.ty.size() as usize;
                for i in 0..n {
                    if v.swz[..i].contains(&v.swz[i]) {
                        return Err("a swizzle written repeats a component".into());
                    }
                }
            }
        }
        Ok(p)
    }

    // ── Conversions ──────────────────────────────────────────────────

    fn convert(&mut self, v: &Val, to: Base) -> Val {
        let Some(from) = v.ty.base() else { return v.clone() };
        if from == to || !v.ty.is_vector() {
            return v.clone();
        }
        let n = v.ty.size();
        let ty = Type::Vec(to, n);
        if v.is_imm() && v.modifier == 0 {
            let imm: [u32; 4] = core::array::from_fn(|i| {
                let x = v.imm[v.swz[i] as usize & 3];
                match (from, to) {
                    (Base::Int, Base::Float) => (x as i32 as f32).to_bits(),
                    (Base::Uint, Base::Float) => (x as f32).to_bits(),
                    (Base::Float, Base::Int) => (f32::from_bits(x) as i32) as u32,
                    (Base::Float, Base::Uint) => f32::from_bits(x) as u32,
                    (Base::Bool, Base::Float) => if x != 0 { 1.0f32.to_bits() } else { 0 },
                    (Base::Bool, _) => u32::from(x != 0),
                    (Base::Float, Base::Bool) => if f32::from_bits(x) != 0.0 { TRUE } else { 0 },
                    (_, Base::Bool) => if x != 0 { TRUE } else { 0 },
                    _ => x,
                }
            });
            return Val::imm(ty, imm);
        }
        match (from, to) {
            (Base::Int, Base::Float) => self.op(op::ITOF, ty, &[v]),
            (Base::Uint, Base::Float) => self.op(op::UTOF, ty, &[v]),
            (Base::Float, Base::Int) => self.op(op::FTOI, ty, &[v]),
            (Base::Float, Base::Uint) => self.op(op::FTOU, ty, &[v]),
            (Base::Bool, Base::Float) => self.op(op::AND, ty, &[v, &Val::float(1.0)]),
            (Base::Bool, _) => self.op(op::AND, ty, &[v, &Val::int(1)]),
            (Base::Float, Base::Bool) => self.op(op::NE, ty, &[v, &Val::float(0.0)]),
            (_, Base::Bool) => self.op(op::INE, ty, &[v, &Val::int(0)]),
            _ => {
                let mut r = v.clone();
                r.ty = ty;
                r
            }
        }
    }

    /// A value as a type, converting what GLSL converts implicitly (and,
    /// `explicit`, what constructors convert).
    fn coerce(&mut self, v: &Val, to: &Type, explicit: bool) -> R<Val> {
        if &v.ty == to {
            return Ok(v.clone());
        }
        match (&v.ty, to) {
            (Type::Vec(from, n), Type::Vec(base, m)) if n == m => {
                if explicit || (*from != Base::Bool && *base == Base::Float) || (*from == Base::Int && *base == Base::Uint) {
                    return Ok(self.convert(v, *base));
                }
            }
            (Type::Array(a, n), Type::Array(b, m)) if a == b && n == m => return Ok(v.clone()),
            _ => {}
        }
        Err(format!("cannot convert from {} to {}", v.ty.name(), to.name()))
    }

    // ── Types ────────────────────────────────────────────────────────

    fn resolve(&mut self, t: &TypeName) -> R<Type> {
        let mut ty = if let Some(fields) = &t.fields {
            let ty = self.struct_from(&t.name, fields)?;
            self.structs.insert(t.name.clone(), match &ty {
                Type::Struct(s) => s.clone(),
                _ => unreachable!(),
            });
            ty
        } else if let Some(b) = basic(&t.name) {
            b
        } else if let Some(s) = self.structs.get(&t.name) {
            Type::Struct(s.clone())
        } else {
            return Err(format!("'{}': unknown type", t.name));
        };
        for size in t.arrays.iter().rev() {
            let n = match size {
                Some(e) => self.const_int(e).ok_or("array size is not a constant")?,
                None => 0,
            };
            if !(0..=65536).contains(&n) {
                return Err("bad array size".into());
            }
            ty = Type::Array(Box::new(ty), n as u32);
            // Nested arrays: their registers in all, which uniforms and
            // temporaries are made of (65536 x 65536 overflowed, #351).
            if ty.regs() > REGS_LARGEST {
                return Err("array too large".into());
            }
        }
        Ok(ty)
    }

    fn struct_from(&mut self, name: &str, fields: &[Field]) -> R<Type> {
        let mut out = Vec::new();
        for f in fields {
            out.push((f.name.clone(), self.resolve(&f.ty)?));
        }
        Ok(struct_type(name, out))
    }

    /// An integer constant expression's value.
    fn const_int(&self, e: &Expr) -> Option<i64> {
        Some(match e {
            Expr::Int(v, _) => *v,
            Expr::Float(v) => *v as i64,
            Expr::Bool(b) => i64::from(*b),
            Expr::Ident(name) => self.consts.get(name).copied().or_else(|| builtin_constant(name))?,
            Expr::Unary("-", a) => -self.const_int(a)?,
            Expr::Unary("+", a) => self.const_int(a)?,
            Expr::Binary(o, a, b) => {
                let (a, b) = (self.const_int(a)?, self.const_int(b)?);
                match *o {
                    "+" => a + b,
                    "-" => a - b,
                    "*" => a * b,
                    "/" => a.checked_div(b)?,
                    "%" => a.checked_rem(b)?,
                    "<<" => a << (b & 31),
                    ">>" => a >> (b & 31),
                    "&" => a & b,
                    "|" => a | b,
                    "^" => a ^ b,
                    _ => return None,
                }
            }
            Expr::Call(t, args) if t.arrays.is_empty() && matches!(t.name.as_str(), "int" | "uint") && args.len() == 1 => {
                self.const_int(&args[0])?
            }
            _ => return None,
        })
    }

    // ── Declarations ─────────────────────────────────────────────────

    fn declare_local(&mut self, d: &VarDecl) -> R<()> {
        let mut ty = self.resolve(&d.ty)?;
        let init = match &d.init {
            Some(e) => Some(self.rvalue(e)?),
            None => None,
        };
        // `float a[] = float[](...)`: the size from the initializer.
        if let (Type::Array(_, 0), Some(v)) = (&ty, &init) {
            ty = v.ty.clone();
        }
        if ty.has_sampler() {
            return Err(format!("'{}': samplers can only be uniforms or parameters", d.name));
        }
        let var = self.tmp(ty.clone());
        if let Some(v) = init {
            let v = self.coerce(&v, &ty, false)?;
            self.copy(&var, &v);
        }
        if d.qualifiers.storage == Storage::Const {
            if let (Some(e), Type::Vec(Base::Int | Base::Uint, 1)) = (&d.init, &ty) {
                if let Some(value) = self.const_int(e) {
                    self.consts.insert(d.name.clone(), value);
                }
            }
        }
        let writable = d.qualifiers.storage != Storage::Const;
        let scope = self.scopes.last_mut().ok_or("no scope")?;
        scope.insert(d.name.clone(), Var { val: var, writable });
        Ok(())
    }

    fn declare_uniform(&mut self, name: &str, ty: Type, q: &Qualifiers, init: Option<&Expr>, block: Option<usize>) -> R<Val> {
        if let Some(entry) = self.layout.uniforms.iter().find(|u| u.name == name) {
            if entry.ty != ty {
                return Err(format!("'{name}': declared as {} and {}", entry.ty.name(), ty.name()));
            }
            return Ok(Val::at(ty, file::CONSTANT_BUFFER, entry.reg));
        }
        if let Some(s) = self.layout.samplers.iter().find(|s| s.name == name) {
            let mut v = Val::at(ty, file::NULL, 0);
            v.sampler = s.index;
            return Ok(v);
        }
        if ty.has_sampler() {
            let count = match &ty {
                Type::Sampler(_) => 1,
                Type::Array(t, n) if matches!(**t, Type::Sampler(_)) => *n,
                _ => return Err(format!("'{name}': samplers in structs are not supported")),
            };
            let kind = match &ty {
                Type::Sampler(k) => *k,
                Type::Array(t, _) => match **t {
                    Type::Sampler(k) => k,
                    _ => SamplerKind::D2,
                },
                _ => SamplerKind::D2,
            };
            let index = self.layout.sampler_slots;
            self.layout.sampler_slots += count;
            self.layout.samplers.push(SamplerEntry { name: name.into(), kind, index, count });
            let _ = q;
            let mut v = Val::at(ty, file::NULL, 0);
            v.sampler = index;
            return Ok(v);
        }
        let default = match init {
            Some(e) => Some(self.constant_value(e, &ty)?),
            None => None,
        };
        let reg = self.layout.registers;
        self.layout.registers += ty.regs();
        self.layout.uniforms.push(UniformEntry { name: name.into(), ty: ty.clone(), reg, builtin: false, default, block });
        Ok(Val::at(ty, file::CONSTANT_BUFFER, reg))
    }

    /// A uniform initializer's value (literals and constructors of them).
    fn constant_value(&mut self, e: &Expr, ty: &Type) -> R<Vec<[u32; 4]>> {
        let mark = (self.program.instructions.len(), self.program.operands.len());
        let v = self.rvalue(e)?;
        let v = self.coerce(&v, ty, false)?;
        self.program.instructions.truncate(mark.0);
        self.program.operands.truncate(mark.1);
        if v.is_imm() {
            return Ok(vec![core::array::from_fn(|i| v.imm[v.swz[i] as usize & 3])]);
        }
        Err("uniform initializers must be constant".into())
    }

    fn declare_block(&mut self, b: &Block) -> R<()> {
        if b.qualifiers.storage != Storage::Uniform {
            return Err(format!("'{}': only uniform blocks are supported", b.name));
        }
        let index = match self.layout.blocks.iter().position(|e| e.name == b.name) {
            Some(i) => i,
            None => {
                self.layout.blocks.push(BlockEntry {
                    name: b.name.clone(),
                    binding: b.qualifiers.binding.map(|v| v as u32),
                    size: 0,
                    map: Vec::new(),
                });
                self.layout.blocks.len() - 1
            }
        };
        let mut fields = Vec::new();
        let mut offset = 0;
        let mut map = Vec::new();
        let first_time = self.layout.blocks[index].map.is_empty() && self.layout.blocks[index].size == 0;
        for m in &b.members {
            let ty = self.resolve(&m.ty)?;
            let gl_name = match &b.instance {
                Some(_) => format!("{}.{}", b.name, m.name),
                None => m.name.clone(),
            };
            let v = self.declare_uniform(&gl_name, ty.clone(), &b.qualifiers, None, Some(index))?;
            let mut leaves = Vec::new();
            offset += std140(&ty, offset, 0, &mut leaves);
            for (byte, reg, n) in leaves {
                map.push((byte, v.reg + reg, n));
            }
            fields.push((m.name.clone(), ty, v));
        }
        if first_time {
            let block = &mut self.layout.blocks[index];
            block.size = offset.div_ceil(16) * 16;
            block.map = map;
        }
        match &b.instance {
            Some(instance) => {
                // Members are consecutive registers: a struct over them.
                let base = fields.first().map_or(0, |f| f.2.reg);
                let ty = struct_type(&b.name, fields.iter().map(|(n, t, _)| (n.clone(), t.clone())).collect());
                self.globals.insert(instance.clone(), Var { val: Val::at(ty, file::CONSTANT_BUFFER, base), writable: false });
            }
            None => {
                for (name, _, v) in fields {
                    self.globals.insert(name, Var { val: v, writable: false });
                }
            }
        }
        Ok(())
    }

    fn declare_global(&mut self, d: &VarDecl) -> R<()> {
        let ty = self.resolve(&d.ty)?;
        let q = &d.qualifiers;
        let storage = q.storage;
        let (val, writable) = match (storage, self.stage) {
            (Storage::Uniform, _) => (self.declare_uniform(&d.name, ty, q, d.init.as_ref(), None)?, false),
            (Storage::Attribute, StageKind::Vertex) | (Storage::In, StageKind::Vertex) => {
                let reg = self.next_input;
                self.next_input += ty.regs();
                self.inputs.push(Interface { name: d.name.clone(), ty: ty.clone(), reg, flat: false, location: q.location.map(|l| l as u32) });
                (Val::at(ty, file::INPUT, reg), false)
            }
            (Storage::Varying, StageKind::Fragment) | (Storage::In, StageKind::Fragment) => {
                let reg = self.next_input;
                self.next_input += ty.regs();
                let flat = q.flat || ty.base().is_some_and(|b| b != Base::Float);
                self.inputs.push(Interface { name: d.name.clone(), ty: ty.clone(), reg, flat, location: q.location.map(|l| l as u32) });
                (Val::at(ty, file::INPUT, reg), false)
            }
            (Storage::Varying | Storage::In, StageKind::Geometry) => (self.geometry_input(&d.name, ty, q.flat)?, false),
            (Storage::Varying, StageKind::Vertex) | (Storage::Out, StageKind::Vertex | StageKind::Geometry) => {
                let reg = self.next_output;
                self.next_output += ty.regs();
                let flat = q.flat || ty.base().is_some_and(|b| b != Base::Float);
                self.outputs.push(Interface { name: d.name.clone(), ty: ty.clone(), reg, flat, location: q.location.map(|l| l as u32) });
                (Val::at(ty, file::OUTPUT, reg), true)
            }
            (Storage::Out, StageKind::Fragment) => {
                let location = q.location.map(|l| l as u32).or_else(|| self.frag_locations.get(&d.name).copied());
                // Dual-source blending's second colour (`index = 1`) is
                // the second output, where the blend reads it.
                let location = match q.index {
                    Some(1) => Some(location.unwrap_or(0) + 1),
                    _ => location,
                };
                let reg = match location {
                    Some(l) => l,
                    None => self.outputs.iter().map(|o| o.reg + o.ty.regs()).max().unwrap_or(0),
                };
                self.next_output = self.next_output.max(reg + ty.regs());
                self.outputs.push(Interface { name: d.name.clone(), ty: ty.clone(), reg, flat: false, location: Some(reg) });
                (Val::at(ty, file::OUTPUT, reg), true)
            }
            (Storage::Attribute, _) => return Err("attributes are for vertex shaders".into()),
            _ => {
                // A global variable or constant: a temporary, set first.
                if ty.has_sampler() {
                    return Err(format!("'{}': samplers must be uniforms", d.name));
                }
                self.scopes.push(HashMap::new());
                let mut local = d.clone();
                local.qualifiers.storage = if storage == Storage::Const { Storage::Const } else { Storage::None };
                self.declare_local(&local)?;
                let var = self.scopes.pop().and_then(|mut s| s.remove(&d.name)).ok_or("declaration lost")?;
                (var.val, storage != Storage::Const)
            }
        };
        self.globals.insert(d.name.clone(), Var { val, writable });
        Ok(())
    }

    // ── Built-in variables ───────────────────────────────────────────

    fn builtin_uniform(&mut self, name: &str, ty: Type) -> Val {
        if let Some(entry) = self.layout.uniforms.iter().find(|u| u.name == name) {
            return Val::at(entry.ty.clone(), file::CONSTANT_BUFFER, entry.reg);
        }
        let reg = self.layout.registers;
        self.layout.registers += ty.regs();
        self.layout.uniforms.push(UniformEntry { name: name.into(), ty: ty.clone(), reg, builtin: true, default: None, block: None });
        Val::at(ty, file::CONSTANT_BUFFER, reg)
    }

    fn builtin_input(&mut self, name: &str, ty: Type, flat: bool) -> Val {
        let reg = self.next_input;
        self.next_input += ty.regs();
        self.inputs.push(Interface { name: name.into(), ty: ty.clone(), reg, flat, location: None });
        Val::at(ty, file::INPUT, reg)
    }

    fn builtin_output(&mut self, name: &str, ty: Type) -> Val {
        let reg = self.next_output;
        self.next_output += ty.regs();
        self.outputs.push(Interface { name: name.into(), ty: ty.clone(), reg, flat: false, location: None });
        Val::at(ty, file::OUTPUT, reg)
    }

    fn builtin_variable(&mut self, name: &str) -> R<Option<Var>> {
        let vec4 = Type::Vec(Base::Float, 4);
        let mat4 = Type::Mat(4, 4);
        let ro = |val: Val| Some(Var { val, writable: false });
        let rw = |val: Val| Some(Var { val, writable: true });
        if let Some(v) = builtin_constant(name) {
            return Ok(ro(Val::int(v as i32)));
        }
        if self.stage == StageKind::Geometry {
            if let Some(var) = self.geometry_builtin(name)? {
                return Ok(Some(var));
            }
        }
        Ok(match (self.stage, name) {
            (_, "gl_ModelViewMatrix" | "gl_ProjectionMatrix" | "gl_ModelViewProjectionMatrix" | "gl_ModelViewMatrixInverse"
            | "gl_ProjectionMatrixInverse" | "gl_ModelViewProjectionMatrixInverse" | "gl_ModelViewMatrixTranspose"
            | "gl_ProjectionMatrixTranspose" | "gl_ModelViewProjectionMatrixTranspose" | "gl_ModelViewMatrixInverseTranspose") => {
                ro(self.builtin_uniform(name, mat4))
            }
            (_, "gl_NormalMatrix") => ro(self.builtin_uniform(name, Type::Mat(3, 3))),
            (_, "gl_TextureMatrix") => ro(self.builtin_uniform(name, Type::Array(Box::new(mat4), 8))),
            (_, "gl_LightSource") => {
                let light = struct_type(
                    "gl_LightSourceParameters",
                    [
                        ("ambient", vec4.clone()),
                        ("diffuse", vec4.clone()),
                        ("specular", vec4.clone()),
                        ("position", vec4.clone()),
                        ("halfVector", vec4.clone()),
                        ("spotDirection", Type::Vec(Base::Float, 3)),
                        ("spotExponent", FLOAT),
                        ("spotCutoff", FLOAT),
                        ("spotCosCutoff", FLOAT),
                        ("constantAttenuation", FLOAT),
                        ("linearAttenuation", FLOAT),
                        ("quadraticAttenuation", FLOAT),
                    ]
                    .into_iter()
                    .map(|(n, t)| (n.to_string(), t))
                    .collect(),
                );
                ro(self.builtin_uniform(name, Type::Array(Box::new(light), 8)))
            }
            (_, "gl_FrontMaterial" | "gl_BackMaterial") => {
                let material = struct_type(
                    "gl_MaterialParameters",
                    ["emission", "ambient", "diffuse", "specular"]
                        .iter()
                        .map(|n| (n.to_string(), vec4.clone()))
                        .chain([("shininess".to_string(), FLOAT)])
                        .collect(),
                );
                ro(self.builtin_uniform(name, material))
            }
            (_, "gl_LightModel") => {
                let model = struct_type("gl_LightModelParameters", vec![("ambient".into(), vec4.clone())]);
                ro(self.builtin_uniform(name, model))
            }
            (_, "gl_FrontLightModelProduct" | "gl_BackLightModelProduct") => {
                let product = struct_type("gl_LightModelProducts", vec![("sceneColor".into(), vec4.clone())]);
                ro(self.builtin_uniform(name, product))
            }
            (_, "gl_FrontLightProduct" | "gl_BackLightProduct") => {
                let product = struct_type(
                    "gl_LightProducts",
                    ["ambient", "diffuse", "specular"].iter().map(|n| (n.to_string(), vec4.clone())).collect(),
                );
                ro(self.builtin_uniform(name, Type::Array(Box::new(product), 8)))
            }
            (_, "gl_DepthRange") => {
                let range = struct_type(
                    "gl_DepthRangeParameters",
                    vec![("near".into(), FLOAT), ("far".into(), FLOAT), ("diff".into(), FLOAT)],
                );
                ro(self.builtin_uniform(name, range))
            }
            (_, "gl_Fog") => {
                let fog = struct_type(
                    "gl_FogParameters",
                    vec![
                        ("color".into(), vec4.clone()),
                        ("density".into(), FLOAT),
                        ("start".into(), FLOAT),
                        ("end".into(), FLOAT),
                        ("scale".into(), FLOAT),
                    ],
                );
                ro(self.builtin_uniform(name, fog))
            }
            (StageKind::Vertex, "gl_Vertex" | "gl_Color" | "gl_SecondaryColor") => ro(self.builtin_input(name, vec4, false)),
            (StageKind::Vertex, "gl_Normal") => ro(self.builtin_input(name, Type::Vec(Base::Float, 3), false)),
            (StageKind::Vertex, "gl_FogCoord") => ro(self.builtin_input(name, FLOAT, false)),
            (StageKind::Vertex, n) if n.starts_with("gl_MultiTexCoord") && n[16..].parse::<u32>().is_ok_and(|i| i < 8) => {
                ro(self.builtin_input(name, vec4, false))
            }
            (StageKind::Vertex, "gl_VertexID" | "gl_InstanceID") => ro(self.builtin_input(name, INT, true)),
            (StageKind::Vertex, "gl_Position") => rw(Val::at(vec4, file::OUTPUT, 0)),
            (StageKind::Vertex, "gl_PointSize" | "gl_FogFragCoord") => rw(self.builtin_output(name, FLOAT)),
            (StageKind::Vertex, "gl_FrontColor" | "gl_BackColor" | "gl_FrontSecondaryColor" | "gl_BackSecondaryColor" | "gl_ClipVertex") => {
                rw(self.builtin_output(name, vec4))
            }
            (StageKind::Vertex, "gl_TexCoord") => rw(self.builtin_output(name, Type::Array(Box::new(vec4), 8))),
            (StageKind::Vertex, "gl_ClipDistance") => rw(self.builtin_output(name, Type::Array(Box::new(FLOAT), 8))),
            (StageKind::Fragment, "gl_FragCoord") => ro(self.builtin_input(name, vec4, false)),
            (StageKind::Fragment, "gl_FrontFacing") => ro(self.builtin_input(name, BOOL, true)),
            (StageKind::Fragment, "gl_PointCoord") => ro(self.builtin_input(name, Type::Vec(Base::Float, 2), false)),
            (StageKind::Fragment, "gl_Color" | "gl_SecondaryColor") => ro(self.builtin_input(name, vec4, false)),
            (StageKind::Fragment, "gl_FogFragCoord") => ro(self.builtin_input(name, FLOAT, false)),
            (StageKind::Fragment, "gl_PrimitiveID") => ro(self.builtin_input(name, INT, true)),
            (StageKind::Fragment, "gl_TexCoord") => ro(self.builtin_input(name, Type::Array(Box::new(vec4), 8), false)),
            (StageKind::Fragment, "gl_FragColor") => {
                self.broadcast = true;
                self.next_output = self.next_output.max(1);
                rw(Val::at(vec4, file::OUTPUT, 0))
            }
            (StageKind::Fragment, "gl_FragData") => {
                self.next_output = self.next_output.max(8);
                rw(Val::at(Type::Array(Box::new(vec4), 8), file::OUTPUT, 0))
            }
            (StageKind::Fragment, "gl_FragDepth") => {
                self.writes_depth = true;
                rw(Val::at(FLOAT, file::OUTPUT_DEPTH, 0))
            }
            _ => None,
        })
    }

    // ── Expressions ──────────────────────────────────────────────────

    fn rvalue(&mut self, e: &Expr) -> R<Val> {
        match e {
            Expr::Int(v, unsigned) => Ok(Val::imm(Type::Vec(if *unsigned { Base::Uint } else { Base::Int }, 1), [*v as u32; 4])),
            Expr::Float(v) => Ok(Val::float(*v)),
            Expr::Bool(b) => Ok(Val::imm(BOOL, [if *b { TRUE } else { 0 }; 4])),
            Expr::Ident(_) | Expr::Field(..) | Expr::Index(..) => {
                let p = self.place(e)?;
                let v = self.read(&p);
                Ok(v)
            }
            Expr::Length(base) => {
                let p = self.place(base)?;
                match p.ty() {
                    Type::Array(_, n) => Ok(Val::int(n as i32)),
                    Type::Vec(_, n) => Ok(Val::int(i32::from(n))),
                    Type::Mat(c, _) => Ok(Val::int(i32::from(c))),
                    t => Err(format!("{} has no length", t.name())),
                }
            }
            Expr::Unary(o, a) => {
                let v = self.rvalue(a)?;
                self.unary(o, v)
            }
            Expr::PreInc(a, up) | Expr::PostInc(a, up) => {
                let p = self.writable(a)?;
                let old = self.read(&p);
                let old = self.copy_out(&old);
                let one = match old.ty.base() {
                    Some(Base::Float) => Val::float(1.0),
                    Some(Base::Int | Base::Uint) => Val::int(1),
                    _ => return Err("++/-- need a number".into()),
                };
                let new = self.arith(if *up { "+" } else { "-" }, old.clone(), one)?;
                self.write(&p, &new);
                Ok(if matches!(e, Expr::PreInc(..)) { new } else { old })
            }
            Expr::Assign(o, l, r) => {
                let value = self.rvalue(r)?;
                let p = self.writable(l)?;
                let ty = p.ty();
                let value = match o {
                    Some(o) => {
                        let current = self.read(&p);
                        self.binary(o, current, value)?
                    }
                    None => value,
                };
                let value = self.coerce(&value, &ty, false)?;
                self.write(&p, &value);
                Ok(value)
            }
            Expr::Ternary(c, a, b) => {
                let c = self.rvalue(c)?;
                let c = self.coerce(&c, &BOOL, false)?;
                // Plain values: a select; else the branches as code.
                if is_simple(a) && is_simple(b) {
                    let x = self.rvalue(a)?;
                    let y = self.rvalue(b)?;
                    let (x, y) = self.unify(x, y)?;
                    if x.ty.is_vector() {
                        let n = x.ty.size();
                        return Ok(self.op(op::MOVC, x.ty.clone(), &[&c.widen(n), &x, &y]));
                    }
                }
                self.emit_full(op::IF, true, 0, &[self.src(&c)]);
                let x = self.rvalue(a)?;
                let out = self.tmp(x.ty.clone());
                self.copy(&out, &x);
                self.emit(op::ELSE, &[]);
                let y = self.rvalue(b)?;
                let y = self.coerce(&y, &out.ty, false)?;
                self.copy(&out, &y);
                self.emit(op::ENDIF, &[]);
                Ok(out)
            }
            Expr::Binary(o, a, b) if matches!(*o, "&&" | "||") => {
                let x = self.rvalue(a)?;
                let x = self.coerce(&x, &BOOL, false)?;
                let out = self.tmp(BOOL);
                self.copy(&out, &x);
                self.emit_full(op::IF, *o == "&&", 0, &[self.src(&out)]);
                let y = self.rvalue(b)?;
                let y = self.coerce(&y, &BOOL, false)?;
                self.copy(&out, &y);
                self.emit(op::ENDIF, &[]);
                Ok(out)
            }
            Expr::Binary(o, a, b) => {
                let x = self.rvalue(a)?;
                let y = self.rvalue(b)?;
                self.binary(o, x, y)
            }
            Expr::Comma(a, b) => {
                self.rvalue(a)?;
                self.rvalue(b)
            }
            Expr::Call(t, args) => self.call(t, args),
        }
    }

    /// A value in a temporary of its own (not changed by later writes).
    fn copy_out(&mut self, v: &Val) -> Val {
        if v.is_imm() {
            return v.clone();
        }
        let t = self.tmp(v.ty.clone());
        self.copy(&t, v);
        t
    }

    fn unary(&mut self, o: &str, v: Val) -> R<Val> {
        match (o, v.ty.clone()) {
            ("+", _) => Ok(v),
            ("-", Type::Vec(Base::Float, _)) if v.is_imm() && v.modifier == 0 => {
                let mut n = v.clone();
                n.imm = v.imm.map(|x| x ^ 0x8000_0000);
                Ok(n)
            }
            ("-", Type::Vec(Base::Int, _)) if v.is_imm() && v.modifier == 0 => {
                let mut n = v.clone();
                n.imm = v.imm.map(|x| (x as i32).wrapping_neg() as u32);
                Ok(n)
            }
            ("-", Type::Vec(Base::Float, _)) => {
                let mut n = v.clone();
                n.modifier ^= 1;
                Ok(n)
            }
            ("-", Type::Vec(b @ (Base::Int | Base::Uint), n)) => Ok(self.op(op::INEG, Type::Vec(b, n), &[&v])),
            ("-", Type::Mat(c, r)) => {
                let out = self.tmp(Type::Mat(c, r));
                for i in 0..u32::from(c) {
                    let mut col = v.sub(i, Type::Vec(Base::Float, r));
                    col.modifier ^= 1;
                    let to = out.sub(i, Type::Vec(Base::Float, r));
                    self.mov_into(&to, &col);
                }
                Ok(out)
            }
            ("!", Type::Vec(Base::Bool, 1)) => Ok(self.op(op::NOT, BOOL, &[&v])),
            ("~", Type::Vec(b @ (Base::Int | Base::Uint), n)) => Ok(self.op(op::NOT, Type::Vec(b, n), &[&v])),
            _ => Err(format!("'{o}' does not apply to {}", v.ty.name())),
        }
    }

    /// Two operands made the same type (scalars widened, ints to floats).
    fn unify(&mut self, a: Val, b: Val) -> R<(Val, Val)> {
        if a.ty == b.ty {
            return Ok((a, b));
        }
        match (a.ty.clone(), b.ty.clone()) {
            (Type::Vec(x, n), Type::Vec(y, m)) if n == m || n == 1 || m == 1 => {
                let base = if x == y {
                    x
                } else if x == Base::Bool || y == Base::Bool {
                    return Err(format!("cannot mix {} and {}", a.ty.name(), b.ty.name()));
                } else {
                    x.max(y)
                };
                let k = n.max(m);
                let a = self.convert(&a, base).widen(k);
                let b = self.convert(&b, base).widen(k);
                Ok((a, b))
            }
            _ => Err(format!("cannot combine {} and {}", a.ty.name(), b.ty.name())),
        }
    }

    fn binary(&mut self, o: &str, a: Val, b: Val) -> R<Val> {
        match o {
            "==" | "!=" => self.equality(o == "==", a, b),
            "<" | ">" | "<=" | ">=" => {
                let (a, b) = self.unify(a, b)?;
                if !a.ty.is_scalar() {
                    return Err(format!("'{o}' compares scalars (use lessThan...)"));
                }
                Ok(self.compare(o, &a, &b, 1))
            }
            "^^" => {
                let a = self.coerce(&a, &BOOL, false)?;
                let b = self.coerce(&b, &BOOL, false)?;
                Ok(self.op(op::XOR, BOOL, &[&a, &b]))
            }
            _ => self.arith(o, a, b),
        }
    }

    /// Component-wise comparison (`n` components) of two unified values.
    fn compare(&mut self, o: &str, a: &Val, b: &Val, n: u8) -> Val {
        let base = a.ty.base().unwrap_or(Base::Float);
        let ty = Type::Vec(Base::Bool, n);
        let (lt, ge, eq, ne) = match base {
            Base::Float => (op::LT, op::GE, op::EQ, op::NE),
            Base::Uint => (op::ULT, op::UGE, op::IEQ, op::INE),
            _ => (op::ILT, op::IGE, op::IEQ, op::INE),
        };
        match o {
            "<" => self.op(lt, ty, &[a, b]),
            ">" => self.op(lt, ty, &[b, a]),
            "<=" => self.op(ge, ty, &[b, a]),
            ">=" => self.op(ge, ty, &[a, b]),
            "==" => self.op(eq, ty, &[a, b]),
            _ => self.op(ne, ty, &[a, b]),
        }
    }

    fn equality(&mut self, equal: bool, a: Val, b: Val) -> R<Val> {
        let (a, b) = if a.ty.is_vector() && b.ty.is_vector() { self.unify(a, b)? } else { (a, b) };
        if a.ty != b.ty {
            return Err(format!("cannot compare {} and {}", a.ty.name(), b.ty.name()));
        }
        // All registers' components equal.
        let mut all: Option<Val> = None;
        for (offset, n, base) in a.ty.leaves() {
            let x = a.sub(offset, Type::Vec(base, n));
            let y = b.sub(offset, Type::Vec(base, n));
            let e = self.compare("==", &x, &y, n);
            for c in 0..n {
                let comp = e.component(c);
                all = Some(match all {
                    None => comp,
                    Some(acc) => self.op(op::AND, BOOL, &[&acc, &comp]),
                });
            }
        }
        let all = all.unwrap_or(Val::imm(BOOL, [TRUE; 4]));
        Ok(if equal { all } else { self.op(op::NOT, BOOL, &[&all]) })
    }

    fn arith(&mut self, o: &str, a: Val, b: Val) -> R<Val> {
        match (a.ty.clone(), b.ty.clone()) {
            (Type::Mat(c, r), Type::Mat(c2, r2)) if o == "*" => {
                if c != r2 {
                    return Err("matrix sizes do not match".into());
                }
                let out = self.tmp(Type::Mat(c2, r));
                for j in 0..u32::from(c2) {
                    let col = b.sub(j, Type::Vec(Base::Float, r2));
                    let v = self.mat_vec(&a, &col)?;
                    self.copy(&out.sub(j, Type::Vec(Base::Float, r)), &v);
                }
                return Ok(out);
            }
            (Type::Mat(c, _), Type::Vec(_, n)) if o == "*" && n > 1 => {
                if n != c {
                    return Err("matrix and vector sizes do not match".into());
                }
                let b = self.convert(&b, Base::Float);
                return self.mat_vec(&a, &b);
            }
            (Type::Vec(_, n), Type::Mat(c, r)) if o == "*" && n > 1 => {
                if n != r {
                    return Err("vector and matrix sizes do not match".into());
                }
                let a = self.convert(&a, Base::Float);
                let out = self.tmp(Type::Vec(Base::Float, c));
                for j in 0..c {
                    let col = b.sub(u32::from(j), Type::Vec(Base::Float, r));
                    let d = self.dot(&a, &col);
                    self.mov_into(&out.component(j), &d);
                }
                return Ok(out);
            }
            (Type::Mat(c, r), other) | (other, Type::Mat(c, r)) if matches!(o, "+" | "-" | "*" | "/") => {
                let left_is_matrix = matches!(a.ty, Type::Mat(..));
                if !(other == Type::Mat(c, r) || other.is_scalar()) {
                    return Err(format!("cannot combine {} and {}", a.ty.name(), b.ty.name()));
                }
                let out = self.tmp(Type::Mat(c, r));
                let col_ty = Type::Vec(Base::Float, r);
                for j in 0..u32::from(c) {
                    let pick = |v: &Val, g: &mut Self| -> Val {
                        if matches!(v.ty, Type::Mat(..)) {
                            v.sub(j, col_ty.clone())
                        } else {
                            g.convert(v, Base::Float).widen(r)
                        }
                    };
                    let (x, y) = (pick(&a, self), pick(&b, self));
                    let _ = left_is_matrix;
                    let v = self.vector_arith(o, x, y)?;
                    self.copy(&out.sub(j, col_ty.clone()), &v);
                }
                return Ok(out);
            }
            _ => {}
        }
        let (a, b) = self.unify(a, b)?;
        self.vector_arith(o, a, b)
    }

    fn vector_arith(&mut self, o: &str, a: Val, b: Val) -> R<Val> {
        let ty = a.ty.clone();
        let Type::Vec(base, _) = ty else { return Err(format!("'{o}' does not apply to {}", ty.name())) };
        if base == Base::Bool {
            return Err(format!("'{o}' does not apply to booleans"));
        }
        let float = base == Base::Float;
        Ok(match (o, float) {
            ("+", true) => self.op(op::ADD, ty, &[&a, &b]),
            ("+", false) => self.op(op::IADD, ty, &[&a, &b]),
            ("-", true) => {
                let mut nb = b.clone();
                nb.modifier ^= 1;
                self.op(op::ADD, ty, &[&a, &nb])
            }
            ("-", false) => {
                let nb = self.op(op::INEG, ty.clone(), &[&b]);
                self.op(op::IADD, ty, &[&a, &nb])
            }
            ("*", true) => self.op(op::MUL, ty, &[&a, &b]),
            ("*", false) => self.op2(op::IMUL, ty, false, &[&a, &b]),
            ("/", true) => self.op(op::DIV, ty, &[&a, &b]),
            ("/", false) if base == Base::Uint => self.op2(op::UDIV, ty, true, &[&a, &b]),
            ("/", false) => self.idiv(&a, &b),
            ("%", false) if base == Base::Uint => self.op2(op::UDIV, ty, false, &[&a, &b]),
            ("%", false) => {
                let q = self.idiv(&a, &b);
                let p = self.op2(op::IMUL, ty.clone(), false, &[&q, &b]);
                let np = self.op(op::INEG, ty.clone(), &[&p]);
                self.op(op::IADD, ty, &[&a, &np])
            }
            ("<<", false) => self.op(op::ISHL, ty, &[&a, &b]),
            (">>", false) if base == Base::Uint => self.op(op::USHR, ty, &[&a, &b]),
            (">>", false) => self.op(op::ISHR, ty, &[&a, &b]),
            ("&", false) => self.op(op::AND, ty, &[&a, &b]),
            ("|", false) => self.op(op::OR, ty, &[&a, &b]),
            ("^", false) => self.op(op::XOR, ty, &[&a, &b]),
            _ => return Err(format!("'{o}' does not apply to {}", ty.name())),
        })
    }

    /// Signed division, truncating (through floats: exact to 2^24).
    fn idiv(&mut self, a: &Val, b: &Val) -> Val {
        let n = a.ty.size();
        let fty = Type::Vec(Base::Float, n);
        let x = self.op(op::ITOF, fty.clone(), &[a]);
        let y = self.op(op::ITOF, fty.clone(), &[b]);
        let q = self.op(op::DIV, fty.clone(), &[&x, &y]);
        let q = self.op(op::ROUND_Z, fty, &[&q]);
        self.op(op::FTOI, a.ty.clone(), &[&q])
    }

    fn dot(&mut self, a: &Val, b: &Val) -> Val {
        match a.ty.size() {
            1 => self.op(op::MUL, FLOAT, &[a, b]),
            2 => self.op(op::DP2, FLOAT, &[a, b]),
            3 => self.op(op::DP3, FLOAT, &[a, b]),
            _ => self.op(op::DP4, FLOAT, &[a, b]),
        }
    }

    fn mat_vec(&mut self, m: &Val, v: &Val) -> R<Val> {
        let Type::Mat(c, r) = m.ty else { return Err("not a matrix".into()) };
        let ty = Type::Vec(Base::Float, r);
        let mut acc = self.op(op::MUL, ty.clone(), &[&m.sub(0, ty.clone()), &v.component(0).widen(r)]);
        for i in 1..c {
            acc = self.op(op::MAD, ty.clone(), &[&m.sub(u32::from(i), ty.clone()), &v.component(i).widen(r), &acc]);
        }
        Ok(acc)
    }

    // ── Calls and constructors ──────────────────────────────────────

    fn call(&mut self, t: &TypeName, args: &[Expr]) -> R<Val> {
        let is_type = !t.arrays.is_empty() || basic(&t.name).is_some() || self.structs.contains_key(&t.name);
        if is_type {
            let ty = self.resolve(t)?;
            let mut values = Vec::with_capacity(args.len());
            for a in args {
                values.push(self.rvalue(a)?);
            }
            return self.construct(ty, values);
        }
        if self.functions.iter().any(|f| f.name == t.name) {
            return self.call_user(&t.name, args);
        }
        if let Some(done) = self.geometry_call(&t.name, args.len()) {
            return done;
        }
        let mut values = Vec::with_capacity(args.len());
        for a in args {
            values.push(self.rvalue(a)?);
        }
        self.builtin_function(&t.name, values)
    }

    fn construct(&mut self, ty: Type, args: Vec<Val>) -> R<Val> {
        if args.is_empty() {
            return Err(format!("{}: no arguments", ty.name()));
        }
        match ty.clone() {
            Type::Vec(base, n) => {
                if args.len() == 1 && args[0].ty.is_scalar() {
                    return Ok(self.convert(&args[0], base).widen(n));
                }
                // The arguments' components in order.
                let mut comps: Vec<Val> = Vec::new();
                for a in &args {
                    match &a.ty {
                        Type::Vec(_, m) => comps.extend((0..*m).map(|c| a.component(c))),
                        Type::Mat(c, r) => {
                            for i in 0..u32::from(*c) {
                                let col = a.sub(i, Type::Vec(Base::Float, *r));
                                comps.extend((0..*r).map(|k| col.component(k)));
                            }
                        }
                        _ => return Err(format!("{} from {}", ty.name(), a.ty.name())),
                    }
                }
                if comps.len() < n as usize {
                    return Err(format!("{}: not enough components", ty.name()));
                }
                comps.truncate(n as usize);
                if comps.iter().all(|c| c.is_imm() && c.modifier == 0) {
                    let converted: Vec<Val> = comps.iter().map(|c| self.convert(c, base)).collect();
                    let imm: [u32; 4] = core::array::from_fn(|i| converted.get(i).or(converted.last()).map_or(0, |c| c.imm[c.swz[0] as usize]));
                    return Ok(Val::imm(ty, imm));
                }
                let out = self.tmp(ty.clone());
                for (i, c) in comps.iter().enumerate() {
                    let c = self.convert(c, base);
                    self.mov_into(&out.component(i as u8), &c);
                }
                Ok(out)
            }
            Type::Mat(c, r) => {
                let out = self.tmp(ty.clone());
                let col_ty = Type::Vec(Base::Float, r);
                if args.len() == 1 && args[0].ty.is_scalar() {
                    let s = self.convert(&args[0], Base::Float);
                    for i in 0..c {
                        self.mov_into(&out.sub(u32::from(i), col_ty.clone()), &Val::imm(col_ty.clone(), [0; 4]));
                        if i < r {
                            self.mov_into(&out.sub(u32::from(i), col_ty.clone()).component(i), &s);
                        }
                    }
                    return Ok(out);
                }
                if args.len() == 1 {
                    if let Type::Mat(c2, r2) = args[0].ty {
                        for i in 0..c {
                            let col = out.sub(u32::from(i), col_ty.clone());
                            for k in 0..r {
                                let v = if i < c2 && k < r2 {
                                    args[0].sub(u32::from(i), Type::Vec(Base::Float, r2)).component(k)
                                } else {
                                    Val::float(if i == k { 1.0 } else { 0.0 })
                                };
                                self.mov_into(&col.component(k), &v);
                            }
                        }
                        return Ok(out);
                    }
                }
                let mut comps: Vec<Val> = Vec::new();
                for a in &args {
                    match &a.ty {
                        Type::Vec(_, m) => {
                            let a = self.convert(a, Base::Float);
                            comps.extend((0..*m).map(|k| a.component(k)));
                        }
                        _ => return Err(format!("{} from {}", ty.name(), a.ty.name())),
                    }
                }
                if comps.len() < usize::from(c) * usize::from(r) {
                    return Err(format!("{}: not enough components", ty.name()));
                }
                for i in 0..c {
                    let col = out.sub(u32::from(i), col_ty.clone());
                    for k in 0..r {
                        let v = comps[usize::from(i) * usize::from(r) + usize::from(k)].clone();
                        self.mov_into(&col.component(k), &v);
                    }
                }
                Ok(out)
            }
            Type::Struct(s) => {
                if args.len() != s.fields.len() {
                    return Err(format!("{}: {} arguments for {} fields", s.name, args.len(), s.fields.len()));
                }
                let out = self.tmp(ty.clone());
                let mut offset = 0;
                for ((_, t), a) in s.fields.iter().zip(&args) {
                    let v = self.coerce(a, t, false)?;
                    self.copy(&out.sub(offset, t.clone()), &v);
                    offset += t.regs();
                }
                Ok(out)
            }
            Type::Array(t, n) => {
                let n = if n == 0 { args.len() as u32 } else { n };
                if args.len() as u32 != n {
                    return Err(format!("array of {n} from {} values", args.len()));
                }
                let ty = Type::Array(t.clone(), n);
                let out = self.tmp(ty.clone());
                for (i, a) in args.iter().enumerate() {
                    let v = self.coerce(a, &t, false)?;
                    self.copy(&out.sub(i as u32 * t.regs(), *t.clone()), &v);
                }
                Ok(out)
            }
            _ => Err(format!("cannot construct {}", ty.name())),
        }
    }

    fn call_user(&mut self, name: &str, args: &[Expr]) -> R<Val> {
        let mut places = Vec::with_capacity(args.len());
        for a in args {
            places.push(self.place(a)?);
        }
        let types: Vec<Type> = places.iter().map(Place::ty).collect();
        // The overload: exact, else with implicit conversions.
        let mut chosen = None;
        for exact in [true, false] {
            for (index, f) in self.functions.clone().iter().enumerate() {
                if f.name != name || f.params.len() != args.len() {
                    continue;
                }
                let mut ok = true;
                for (p, t) in f.params.iter().zip(&types) {
                    let pt = self.resolve(&p.ty)?;
                    let fits = &pt == t
                        || (!exact
                            && matches!((&pt, t), (Type::Vec(Base::Float, n), Type::Vec(Base::Int | Base::Uint, m)) if n == m))
                        || matches!((&pt, t), (Type::Sampler(_), Type::Sampler(_)));
                    if !fits {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    // A definition is preferred over a prototype.
                    let defined = self.functions.iter().position(|g| {
                        g.name == f.name && g.body.is_some() && g.params.iter().map(|p| &p.ty).eq(f.params.iter().map(|p| &p.ty))
                    });
                    chosen = Some(defined.unwrap_or(index));
                    break;
                }
            }
            if chosen.is_some() {
                break;
            }
        }
        let index = chosen.ok_or_else(|| format!("'{name}': no overload for ({})", types.iter().map(Type::name).collect::<Vec<_>>().join(", ")))?;
        let f = self.functions[index].clone();
        if f.body.is_none() {
            return Err(format!("'{name}': declared but not defined"));
        }
        let samplers: Vec<Option<u32>> = places
            .iter()
            .map(|p| match p {
                Place::At(v) if v.ty.has_sampler() => Some(v.sampler),
                _ => None,
            })
            .collect();
        let instance = match self.instances.iter().position(|i| i.func == index && i.samplers == samplers) {
            Some(i) => i,
            None => {
                let mut params = Vec::new();
                for p in &f.params {
                    let ty = self.resolve(&p.ty)?;
                    params.push(self.tmp(ty));
                }
                let ret_ty = self.resolve(&f.ret)?;
                let ret = if ret_ty == Type::Void { None } else { Some(self.tmp(ret_ty)) };
                let label = self.label_count();
                self.instances.push(Instance { func: index, samplers: samplers.clone(), label, params, ret });
                self.instances.len() - 1
            }
        };
        let inst = self.instances[instance].clone();
        for ((p, place), param) in f.params.iter().zip(&places).zip(&inst.params) {
            if param.ty.has_sampler() || p.storage == Storage::Out {
                continue;
            }
            let v = self.read(place);
            let v = self.coerce(&v, &param.ty, false)?;
            self.copy(param, &v);
        }
        let mut label = operand(file::LABEL, 1, [inst.label, 0, 0]);
        label.mask = 0;
        self.emit(op::CALL, &[label]);
        for ((p, place), param) in f.params.iter().zip(&places).zip(&inst.params) {
            if matches!(p.storage, Storage::Out | Storage::InOut) {
                let target = match place {
                    Place::At(v) if v.file == file::IMMEDIATE32 => return Err("out argument is not a variable".into()),
                    other => other.clone(),
                };
                let v = self.coerce(param, &target.ty(), false)?;
                self.write(&target, &v);
            }
        }
        Ok(match &inst.ret {
            Some(r) => self.copy_out(r),
            None => Val::imm(Type::Void, [0; 4]),
        })
    }

    fn function_body(&mut self, instance: usize) -> R<()> {
        let inst = self.instances[instance].clone();
        let f = self.functions[inst.func].clone();
        let mut label = operand(file::LABEL, 1, [inst.label, 0, 0]);
        label.mask = 0;
        self.emit(op::LABEL, &[label]);
        let mut scope = HashMap::new();
        for ((p, param), sampler) in f.params.iter().zip(&inst.params).zip(&inst.samplers) {
            let mut v = param.clone();
            if let Some(s) = sampler {
                v.sampler = *s;
            }
            scope.insert(p.name.clone(), Var { val: v, writable: true });
        }
        let saved_scopes = core::mem::replace(&mut self.scopes, vec![scope]);
        let saved_ret = self.ret.replace(inst.ret.clone());
        for s in f.body.as_deref().unwrap_or(&[]) {
            self.statement(s)?;
        }
        self.emit(op::RET, &[]);
        self.scopes = saved_scopes;
        self.ret = saved_ret;
        Ok(())
    }

    // ── Built-in functions ──────────────────────────────────────────

    fn float_args(&mut self, args: &[Val]) -> Vec<Val> {
        args.iter().map(|a| self.convert(a, Base::Float)).collect()
    }

    /// The arguments widened to the widest one's size.
    fn same_size(&mut self, args: &[Val]) -> Vec<Val> {
        let n = args.iter().map(|a| a.ty.size()).max().unwrap_or(1);
        args.iter().map(|a| a.widen(n)).collect()
    }

    fn builtin_function(&mut self, name: &str, args: Vec<Val>) -> R<Val> {
        let count = args.len();
        let arity = |n: usize| -> R<()> {
            if count == n {
                Ok(())
            } else {
                Err(format!("'{name}': takes {n} arguments"))
            }
        };
        let f = self.float_args(&args);
        let ty0 = f.first().map(|a| a.ty.clone()).unwrap_or(FLOAT);
        match name {
            "radians" | "degrees" => {
                arity(1)?;
                let k = if name == "radians" { core::f32::consts::PI / 180.0 } else { 180.0 / core::f32::consts::PI };
                Ok(self.op(op::MUL, ty0, &[&f[0], &Val::float(k).widen(4)]))
            }
            "sin" | "cos" => {
                arity(1)?;
                let t = self.tmp(ty0.clone());
                let m = mask(ty0.size());
                let ops = if name == "sin" {
                    [self.dst(&t, m), null(), self.src(&f[0])]
                } else {
                    [null(), self.dst(&t, m), self.src(&f[0])]
                };
                self.emit(op::SINCOS, &ops);
                Ok(t)
            }
            "tan" => {
                arity(1)?;
                let s = self.tmp(ty0.clone());
                let c = self.tmp(ty0.clone());
                let m = mask(ty0.size());
                let ops = [self.dst(&s, m), self.dst(&c, m), self.src(&f[0])];
                self.emit(op::SINCOS, &ops);
                Ok(self.op(op::DIV, ty0, &[&s, &c]))
            }
            "asin" | "acos" => {
                arity(1)?;
                let a = self.acos(&f[0]);
                if name == "acos" {
                    return Ok(a);
                }
                let mut na = a;
                na.modifier ^= 1;
                Ok(self.op(op::ADD, ty0, &[&Val::float(core::f32::consts::FRAC_PI_2), &na]))
            }
            "atan" if count == 1 => Ok(self.atan(&f[0])),
            "atan" => {
                arity(2)?;
                let a = self.same_size(&f);
                Ok(self.atan2(&a[0], &a[1]))
            }
            "pow" => {
                arity(2)?;
                let a = self.same_size(&f);
                let l = self.op(op::LOG, a[0].ty.clone(), &[&a[0]]);
                let m = self.op(op::MUL, a[0].ty.clone(), &[&l, &a[1]]);
                Ok(self.op(op::EXP, a[0].ty.clone(), &[&m]))
            }
            "exp" => {
                arity(1)?;
                let m = self.op(op::MUL, ty0.clone(), &[&f[0], &Val::float(core::f32::consts::LOG2_E)]);
                Ok(self.op(op::EXP, ty0, &[&m]))
            }
            "log" => {
                arity(1)?;
                let l = self.op(op::LOG, ty0.clone(), &[&f[0]]);
                Ok(self.op(op::MUL, ty0, &[&l, &Val::float(core::f32::consts::LN_2)]))
            }
            "exp2" | "log2" | "sqrt" | "inversesqrt" | "floor" | "ceil" | "fract" | "trunc" | "round" | "roundEven" => {
                arity(1)?;
                let code = match name {
                    "exp2" => op::EXP,
                    "log2" => op::LOG,
                    "sqrt" => op::SQRT,
                    "inversesqrt" => op::RSQ,
                    "floor" => op::ROUND_NI,
                    "ceil" => op::ROUND_PI,
                    "fract" => op::FRC,
                    "trunc" => op::ROUND_Z,
                    _ => op::ROUND_NE,
                };
                Ok(self.op(code, ty0, &[&f[0]]))
            }
            "abs" => {
                arity(1)?;
                match args[0].ty.base() {
                    Some(Base::Float) => {
                        let mut v = args[0].clone();
                        v.modifier = 2;
                        Ok(self.op(op::MOV, ty0, &[&v]))
                    }
                    _ => {
                        let n = self.op(op::INEG, args[0].ty.clone(), &[&args[0]]);
                        Ok(self.op(op::IMAX, args[0].ty.clone(), &[&args[0], &n]))
                    }
                }
            }
            "sign" => {
                arity(1)?;
                if args[0].ty.base() == Some(Base::Float) {
                    let n = ty0.size();
                    let zero = Val::float(0.0).widen(n);
                    let pos = self.op(op::LT, Type::Vec(Base::Bool, n), &[&zero, &f[0]]);
                    let neg = self.op(op::LT, Type::Vec(Base::Bool, n), &[&f[0], &zero]);
                    let p = self.op(op::AND, ty0.clone(), &[&pos, &Val::float(1.0).widen(n)]);
                    let q = self.op(op::AND, ty0.clone(), &[&neg, &Val::float(1.0).widen(n)]);
                    let mut nq = q;
                    nq.modifier ^= 1;
                    Ok(self.op(op::ADD, ty0, &[&p, &nq]))
                } else {
                    let t = args[0].ty.clone();
                    let lo = self.op(op::IMAX, t.clone(), &[&args[0], &Val::int(-1).widen(t.size())]);
                    Ok(self.op(op::IMIN, t.clone(), &[&lo, &Val::int(1).widen(t.size())]))
                }
            }
            "mod" => {
                arity(2)?;
                let a = self.same_size(&f);
                let ty = a[0].ty.clone();
                let q = self.op(op::DIV, ty.clone(), &[&a[0], &a[1]]);
                let fl = self.op(op::ROUND_NI, ty.clone(), &[&q]);
                let p = self.op(op::MUL, ty.clone(), &[&fl, &a[1]]);
                let mut np = p;
                np.modifier ^= 1;
                Ok(self.op(op::ADD, ty, &[&a[0], &np]))
            }
            "min" | "max" => {
                arity(2)?;
                let (a, b) = self.unify(args[0].clone(), args[1].clone())?;
                let code = match (a.ty.base(), name) {
                    (Some(Base::Float), "min") => op::MIN,
                    (Some(Base::Float), _) => op::MAX,
                    (Some(Base::Uint), "min") => op::UMIN,
                    (Some(Base::Uint), _) => op::UMAX,
                    (_, "min") => op::IMIN,
                    _ => op::IMAX,
                };
                Ok(self.op(code, a.ty.clone(), &[&a, &b]))
            }
            "clamp" => {
                arity(3)?;
                let lo = self.builtin_function("max", vec![args[0].clone(), args[1].clone()])?;
                self.builtin_function("min", vec![lo, args[2].clone()])
            }
            "mix" => {
                arity(3)?;
                if args[2].ty.base() == Some(Base::Bool) {
                    let (x, y) = self.unify(args[0].clone(), args[1].clone())?;
                    let c = args[2].widen(x.ty.size());
                    return Ok(self.op(op::MOVC, x.ty.clone(), &[&c, &y, &x]));
                }
                let a = self.same_size(&f);
                let ty = a[0].ty.clone();
                let mut nx = a[0].clone();
                nx.modifier ^= 1;
                let d = self.op(op::ADD, ty.clone(), &[&a[1], &nx]);
                Ok(self.op(op::MAD, ty, &[&d, &a[2], &a[0]]))
            }
            "step" => {
                arity(2)?;
                let a = self.same_size(&f);
                let ty = a[1].ty.clone();
                let ge = self.op(op::GE, Type::Vec(Base::Bool, ty.size()), &[&a[1], &a[0]]);
                Ok(self.op(op::AND, ty.clone(), &[&ge, &Val::float(1.0).widen(ty.size())]))
            }
            "smoothstep" => {
                arity(3)?;
                let a = self.same_size(&f);
                let ty = a[2].ty.clone();
                let mut ne0 = a[0].clone();
                ne0.modifier ^= 1;
                let num = self.op(op::ADD, ty.clone(), &[&a[2], &ne0]);
                let den = self.op(op::ADD, ty.clone(), &[&a[1], &ne0]);
                let t = self.tmp(ty.clone());
                let ops = [self.dst(&t, mask(ty.size())), self.src(&num), self.src(&den)];
                let i = self.emit_full(op::DIV, false, 0, &ops);
                self.program.instructions[i].saturate = true;
                let k = self.op(op::MAD, ty.clone(), &[&t, &Val::float(-2.0).widen(4), &Val::float(3.0).widen(4)]);
                let t2 = self.op(op::MUL, ty.clone(), &[&t, &t]);
                Ok(self.op(op::MUL, ty, &[&t2, &k]))
            }
            "length" => {
                arity(1)?;
                if ty0.is_scalar() {
                    let mut v = f[0].clone();
                    v.modifier = 2;
                    return Ok(self.op(op::MOV, FLOAT, &[&v]));
                }
                let d = self.dot(&f[0], &f[0]);
                Ok(self.op(op::SQRT, FLOAT, &[&d]))
            }
            "distance" => {
                arity(2)?;
                let d = self.arith("-", f[0].clone(), f[1].clone())?;
                self.builtin_function("length", vec![d])
            }
            "dot" => {
                arity(2)?;
                Ok(self.dot(&f[0], &f[1]))
            }
            "cross" => {
                arity(2)?;
                let (a, b) = (&f[0], &f[1]);
                let ty = Type::Vec(Base::Float, 3);
                let m = self.op(op::MUL, ty.clone(), &[&a.swizzle(&[2, 0, 1]), &b.swizzle(&[1, 2, 0])]);
                let mut nm = m;
                nm.modifier ^= 1;
                Ok(self.op(op::MAD, ty, &[&a.swizzle(&[1, 2, 0]), &b.swizzle(&[2, 0, 1]), &nm]))
            }
            "normalize" => {
                arity(1)?;
                if ty0.is_scalar() {
                    return self.builtin_function("sign", vec![f[0].clone()]);
                }
                let d = self.dot(&f[0], &f[0]);
                let r = self.op(op::RSQ, FLOAT, &[&d]);
                Ok(self.op(op::MUL, ty0.clone(), &[&f[0], &r.widen(ty0.size())]))
            }
            "reflect" => {
                arity(2)?;
                let (i, n) = (&f[0], &f[1]);
                let d = self.dot(n, i);
                let d2 = self.op(op::MUL, FLOAT, &[&d, &Val::float(-2.0)]);
                Ok(self.op(op::MAD, i.ty.clone(), &[&d2.widen(i.ty.size()), n, i]))
            }
            "refract" => {
                arity(3)?;
                let (i, n, eta) = (&f[0], &f[1], &f[2]);
                let ty = i.ty.clone();
                let d = self.dot(n, i);
                let dd = self.op(op::MUL, FLOAT, &[&d, &d]);
                let mut ndd = dd;
                ndd.modifier ^= 1;
                let one_minus = self.op(op::ADD, FLOAT, &[&Val::float(1.0), &ndd]);
                let e2 = self.op(op::MUL, FLOAT, &[eta, eta]);
                let mut prod = self.op(op::MUL, FLOAT, &[&e2, &one_minus]);
                prod.modifier ^= 1;
                let k = self.op(op::ADD, FLOAT, &[&Val::float(1.0), &prod]);
                let sk = self.op(op::SQRT, FLOAT, &[&k]);
                let s = self.op(op::MAD, FLOAT, &[eta, &d, &sk]);
                let a = self.op(op::MUL, ty.clone(), &[eta, i]).widen(ty.size());
                let mut ns = s.widen(ty.size());
                ns.modifier ^= 1;
                let r = self.op(op::MAD, ty.clone(), &[&ns, n, &a]);
                let neg = self.op(op::LT, BOOL, &[&k, &Val::float(0.0)]);
                Ok(self.op(op::MOVC, ty.clone(), &[&neg.widen(ty.size()), &Val::float(0.0).widen(4), &r]))
            }
            "faceforward" => {
                arity(3)?;
                let d = self.dot(&f[2], &f[1]);
                let neg = self.op(op::LT, BOOL, &[&d, &Val::float(0.0)]);
                let mut nn = f[0].clone();
                nn.modifier ^= 1;
                Ok(self.op(op::MOVC, ty0.clone(), &[&neg.widen(ty0.size()), &f[0], &nn]))
            }
            "matrixCompMult" => {
                arity(2)?;
                let Type::Mat(c, r) = args[0].ty else { return Err("matrixCompMult takes matrices".into()) };
                let out = self.tmp(args[0].ty.clone());
                let ct = Type::Vec(Base::Float, r);
                for i in 0..u32::from(c) {
                    let v = self.op(op::MUL, ct.clone(), &[&args[0].sub(i, ct.clone()), &args[1].sub(i, ct.clone())]);
                    self.copy(&out.sub(i, ct.clone()), &v);
                }
                Ok(out)
            }
            "transpose" => {
                arity(1)?;
                let Type::Mat(c, r) = args[0].ty else { return Err("transpose takes a matrix".into()) };
                let out = self.tmp(Type::Mat(r, c));
                for i in 0..r {
                    for k in 0..c {
                        let v = args[0].sub(u32::from(k), Type::Vec(Base::Float, r)).component(i);
                        self.mov_into(&out.sub(u32::from(i), Type::Vec(Base::Float, c)).component(k), &v);
                    }
                }
                Ok(out)
            }
            "outerProduct" => {
                arity(2)?;
                let (c, r) = (f[1].ty.size(), f[0].ty.size());
                let out = self.tmp(Type::Mat(c, r));
                for i in 0..c {
                    let v = self.op(op::MUL, Type::Vec(Base::Float, r), &[&f[0], &f[1].component(i).widen(r)]);
                    self.copy(&out.sub(u32::from(i), Type::Vec(Base::Float, r)), &v);
                }
                Ok(out)
            }
            "determinant" | "inverse" => {
                arity(1)?;
                self.matrix_inverse(name, &args[0])
            }
            "lessThan" | "lessThanEqual" | "greaterThan" | "greaterThanEqual" | "equal" | "notEqual" => {
                arity(2)?;
                let (a, b) = self.unify(args[0].clone(), args[1].clone())?;
                let o = match name {
                    "lessThan" => "<",
                    "lessThanEqual" => "<=",
                    "greaterThan" => ">",
                    "greaterThanEqual" => ">=",
                    "equal" => "==",
                    _ => "!=",
                };
                let n = a.ty.size();
                Ok(self.compare(o, &a, &b, n))
            }
            "any" | "all" => {
                arity(1)?;
                let n = args[0].ty.size();
                let mut acc = args[0].component(0);
                for c in 1..n {
                    acc = self.op(if name == "any" { op::OR } else { op::AND }, BOOL, &[&acc, &args[0].component(c)]);
                }
                Ok(acc)
            }
            "not" => {
                arity(1)?;
                Ok(self.op(op::NOT, args[0].ty.clone(), &[&args[0]]))
            }
            "dFdx" | "dFdxFine" | "dFdxCoarse" => {
                arity(1)?;
                Ok(self.op(op::DERIV_RTX, ty0, &[&f[0]]))
            }
            "dFdy" | "dFdyFine" | "dFdyCoarse" => {
                arity(1)?;
                Ok(self.op(op::DERIV_RTY, ty0, &[&f[0]]))
            }
            "fwidth" | "fwidthFine" | "fwidthCoarse" => {
                // |dFdx| + |dFdy|.
                arity(1)?;
                let mut x = self.op(op::DERIV_RTX, ty0.clone(), &[&f[0]]);
                let mut y = self.op(op::DERIV_RTY, ty0.clone(), &[&f[0]]);
                x.modifier = 2;
                y.modifier = 2;
                Ok(self.op(op::ADD, ty0, &[&x, &y]))
            }
            "floatBitsToInt" | "floatBitsToUint" | "intBitsToFloat" | "uintBitsToFloat" => {
                arity(1)?;
                let base = match name {
                    "floatBitsToInt" => Base::Int,
                    "floatBitsToUint" => Base::Uint,
                    _ => Base::Float,
                };
                let mut v = args[0].clone();
                v.ty = Type::Vec(base, v.ty.size());
                Ok(self.op(op::MOV, v.ty.clone(), &[&v]))
            }
            "ftransform" => {
                arity(0)?;
                let m = self.lookup("gl_ModelViewProjectionMatrix")?.val;
                let v = self.lookup("gl_Vertex")?.val;
                self.mat_vec(&m, &v)
            }
            "noise1" | "noise2" | "noise3" | "noise4" => {
                let n = name[5..].parse::<u8>().unwrap_or(1);
                Ok(Val::imm(Type::Vec(Base::Float, n), [0; 4]))
            }
            _ => self.texture_function(name, &args),
        }
    }

    /// acos(x) (Abramowitz & Stegun 4.4.46: |error| < 2e-8).
    fn acos(&mut self, x: &Val) -> Val {
        let ty = x.ty.clone();
        let n = ty.size();
        let mut ax = x.clone();
        ax.modifier = 2;
        let ax = self.op(op::MOV, ty.clone(), &[&ax]);
        let c = [1.570_796_3_f32, -0.214_598_8, 0.088_978_99, -0.050_174_3, 0.030_891_88, -0.017_088_126, 0.006_670_09, -0.001_262_491];
        let mut p = Val::float(c[7]).widen(n);
        for k in (0..7).rev() {
            p = self.op(op::MAD, ty.clone(), &[&p, &ax, &Val::float(c[k]).widen(n)]);
        }
        let mut nax = ax.clone();
        nax.modifier ^= 1;
        let one_minus = self.op(op::ADD, ty.clone(), &[&Val::float(1.0).widen(n), &nax]);
        let s = self.op(op::SQRT, ty.clone(), &[&one_minus]);
        let r = self.op(op::MUL, ty.clone(), &[&s, &p]);
        let neg = self.op(op::LT, Type::Vec(Base::Bool, n), &[x, &Val::float(0.0).widen(n)]);
        let mut nr = r.clone();
        nr.modifier ^= 1;
        let flipped = self.op(op::ADD, ty.clone(), &[&Val::float(core::f32::consts::PI).widen(n), &nr]);
        self.op(op::MOVC, ty, &[&neg, &flipped, &r])
    }

    /// atan on [0, 1] (a minimax polynomial: |error| < 1e-5).
    fn atan_unit(&mut self, t: &Val) -> Val {
        let ty = t.ty.clone();
        let n = ty.size();
        let t2 = self.op(op::MUL, ty.clone(), &[t, t]);
        let c = [0.999_977_26_f32, -0.332_623_47, 0.193_543_46, -0.116_432_87, 0.052_653_32, -0.011_721_2];
        let mut p = Val::float(c[5]).widen(n);
        for k in (0..5).rev() {
            p = self.op(op::MAD, ty.clone(), &[&p, &t2, &Val::float(c[k]).widen(n)]);
        }
        self.op(op::MUL, ty, &[&p, t])
    }

    fn atan(&mut self, x: &Val) -> Val {
        let one = Val::float(1.0).widen(x.ty.size());
        self.atan2(x, &one)
    }

    fn atan2(&mut self, y: &Val, x: &Val) -> Val {
        let ty = y.ty.clone();
        let n = ty.size();
        let bty = Type::Vec(Base::Bool, n);
        let (mut ay, mut ax) = (y.clone(), x.clone());
        ay.modifier = 2;
        ax.modifier = 2;
        let ay = self.op(op::MOV, ty.clone(), &[&ay]);
        let ax = self.op(op::MOV, ty.clone(), &[&ax]);
        let lo = self.op(op::MIN, ty.clone(), &[&ay, &ax]);
        let hi = self.op(op::MAX, ty.clone(), &[&ay, &ax]);
        let t = self.op(op::DIV, ty.clone(), &[&lo, &hi]);
        let zero = Val::float(0.0).widen(n);
        let hi_zero = self.op(op::EQ, bty.clone(), &[&hi, &zero]);
        let t = self.op(op::MOVC, ty.clone(), &[&hi_zero, &zero, &t]);
        let r = self.atan_unit(&t);
        let steep = self.op(op::LT, bty.clone(), &[&ax, &ay]);
        let mut nr = r.clone();
        nr.modifier ^= 1;
        let comp = self.op(op::ADD, ty.clone(), &[&Val::float(core::f32::consts::FRAC_PI_2).widen(n), &nr]);
        let r = self.op(op::MOVC, ty.clone(), &[&steep, &comp, &r]);
        let left = self.op(op::LT, bty.clone(), &[x, &zero]);
        let mut nr = r.clone();
        nr.modifier ^= 1;
        let back = self.op(op::ADD, ty.clone(), &[&Val::float(core::f32::consts::PI).widen(n), &nr]);
        let r = self.op(op::MOVC, ty.clone(), &[&left, &back, &r]);
        let below = self.op(op::LT, bty, &[y, &zero]);
        let mut nr = r.clone();
        nr.modifier ^= 1;
        self.op(op::MOVC, ty, &[&below, &nr, &r])
    }

    fn matrix_inverse(&mut self, name: &str, m: &Val) -> R<Val> {
        let Type::Mat(c, r) = m.ty else { return Err(format!("{name} takes a matrix")) };
        if c != r {
            return Err(format!("{name} takes a square matrix"));
        }
        let col = |i: u32| m.sub(i, Type::Vec(Base::Float, r));
        match c {
            2 => {
                let (a, b) = (col(0), col(1));
                let ad = self.op(op::MUL, FLOAT, &[&a.component(0), &b.component(1)]);
                let mut bc = self.op(op::MUL, FLOAT, &[&b.component(0), &a.component(1)]);
                bc.modifier ^= 1;
                let det = self.op(op::ADD, FLOAT, &[&ad, &bc]);
                if name == "determinant" {
                    return Ok(det);
                }
                let inv = self.op(op::RCP, FLOAT, &[&det]);
                let out = self.tmp(Type::Mat(2, 2));
                let mut nb0 = b.component(0);
                nb0.modifier ^= 1;
                let mut na1 = a.component(1);
                na1.modifier ^= 1;
                let c0 = self.construct(Type::Vec(Base::Float, 2), vec![b.component(1), na1])?;
                let c1 = self.construct(Type::Vec(Base::Float, 2), vec![nb0, a.component(0)])?;
                let c0 = self.op(op::MUL, Type::Vec(Base::Float, 2), &[&c0, &inv.widen(2)]);
                let c1 = self.op(op::MUL, Type::Vec(Base::Float, 2), &[&c1, &inv.widen(2)]);
                self.copy(&out.sub(0, Type::Vec(Base::Float, 2)), &c0);
                self.copy(&out.sub(1, Type::Vec(Base::Float, 2)), &c1);
                Ok(out)
            }
            3 => {
                let (a, b, cc) = (col(0), col(1), col(2));
                let r0 = self.builtin_function("cross", vec![b.clone(), cc.clone()])?;
                let r1 = self.builtin_function("cross", vec![cc.clone(), a.clone()])?;
                let r2 = self.builtin_function("cross", vec![a.clone(), b.clone()])?;
                let det = self.dot(&a, &r0);
                if name == "determinant" {
                    return Ok(det);
                }
                let inv = self.op(op::RCP, FLOAT, &[&det]);
                // inverse = transpose(r0, r1, r2) / det.
                let rows = [r0, r1, r2];
                let out = self.tmp(Type::Mat(3, 3));
                for i in 0..3u8 {
                    for k in 0..3usize {
                        let v = self.op(op::MUL, FLOAT, &[&rows[k].component(i), &inv]);
                        self.mov_into(&out.sub(u32::from(i), Type::Vec(Base::Float, 3)).component(k as u8), &v);
                    }
                }
                Ok(out)
            }
            _ => {
                // 4x4 by cofactor expansion (Cramer's rule).
                let e = |g: &mut Self, ci: u32, ri: u8| -> Val {
                    let _ = g;
                    col(ci).component(ri)
                };
                let mut out_cols: Vec<Vec<Val>> = vec![Vec::new(); 4];
                let mut det_terms = Vec::new();
                for row in 0..4u8 {
                    for column in 0..4u32 {
                        // Minor without `row` and `column`.
                        let rows: Vec<u8> = (0..4).filter(|r| *r != row).collect();
                        let cols: Vec<u32> = (0..4).filter(|c| *c != column).collect();
                        let m3 = self.tmp(Type::Mat(3, 3));
                        for (ci, c3) in cols.iter().enumerate() {
                            for (ri, r3) in rows.iter().enumerate() {
                                let v = e(self, *c3, *r3);
                                self.mov_into(&m3.sub(ci as u32, Type::Vec(Base::Float, 3)).component(ri as u8), &v);
                            }
                        }
                        let minor = self.matrix_inverse("determinant", &m3)?;
                        let sign = if (u32::from(row) + column) % 2 == 0 { 1.0 } else { -1.0 };
                        let cof = self.op(op::MUL, FLOAT, &[&minor, &Val::float(sign)]);
                        if row == 0 {
                            let m0 = col(column).component(0);
                            let t = self.op(op::MUL, FLOAT, &[&cof, &m0]);
                            det_terms.push(t);
                        }
                        // inverse[row][column] (column-major: column `row`) = cof(column,row)
                        out_cols[row as usize].push(cof);
                    }
                }
                let mut det = det_terms[0].clone();
                for t in &det_terms[1..] {
                    det = self.op(op::ADD, FLOAT, &[&det, t]);
                }
                if name == "determinant" {
                    return Ok(det);
                }
                let inv = self.op(op::RCP, FLOAT, &[&det]);
                let out = self.tmp(Type::Mat(4, 4));
                // adj = transpose(cofactors): out column j, row i = cof(row j, column i).
                for (j, cofs) in out_cols.iter().enumerate() {
                    for (i, cof) in cofs.iter().enumerate() {
                        let v = self.op(op::MUL, FLOAT, &[cof, &inv]);
                        // cof is C(row=j, column=i): adj[i][j] lives in column j? adj(r,c) = C(c,r):
                        // element at row i of column j of the inverse is C(j, i).
                        self.mov_into(&out.sub(j as u32, Type::Vec(Base::Float, 4)).component(i as u8), &v);
                    }
                }
                Ok(out)
            }
        }
    }

    fn texture_function(&mut self, name: &str, args: &[Val]) -> R<Val> {
        let sampler_arg = args.first().filter(|a| matches!(a.ty, Type::Sampler(_)));
        let Some(s) = sampler_arg.cloned() else {
            return Err(format!("'{name}': no such function"));
        };
        let Type::Sampler(kind) = s.ty else { unreachable!() };
        let mut resource = operand(file::RESOURCE, 1, [s.sampler, 0, 0]);
        resource.mask = 0;
        let mut sampler = operand(file::SAMPLER, 1, [s.sampler, 0, 0]);
        sampler.mask = 0;
        let vec4 = Type::Vec(Base::Float, 4);
        // textureSize of a multisample or rectangle sampler has no level.
        let coord = match args.get(1) {
            Some(c) => c.clone(),
            None if name == "textureSize" && (kind.multisample() || matches!(kind, SamplerKind::Rect | SamplerKind::Buffer | SamplerKind::BufferInteger)) => Val::int(0),
            None => return Err(format!("'{name}': no coordinates")),
        };
        match name {
            "texture" | "texture1D" | "texture2D" | "texture3D" | "textureCube" | "texture2DRect" | "shadow2D" | "shadow1D" | "shadow2DRect"
            | "textureOffset"
            | "textureProj" | "texture2DProj" | "texture1DProj" | "texture3DProj" | "texture2DRectProj" | "shadow2DProj" | "shadow1DProj"
            | "shadow2DRectProj" | "textureProjOffset"
            | "textureLod" | "texture2DLod" | "textureCubeLod" | "texture1DLod" | "texture3DLod" | "shadow2DLod" | "shadow1DLod"
            | "texture2DLodEXT" | "textureCubeLodEXT" | "textureLodOffset"
            | "textureProjLod" | "texture2DProjLod" | "texture1DProjLod" | "texture3DProjLod" | "shadow2DProjLod" | "shadow1DProjLod"
            | "texture2DProjLodEXT" | "textureProjLodOffset"
            | "textureGrad" | "texture2DGradARB" | "texture1DGradARB" | "texture3DGradARB" | "textureCubeGradARB" | "texture2DRectGradARB"
            | "shadow2DGradARB" | "shadow1DGradARB" | "shadow2DRectGradARB" | "texture2DGradEXT" | "textureCubeGradEXT" | "textureGradOffset"
            | "textureProjGrad" | "texture2DProjGradARB" | "texture1DProjGradARB" | "texture3DProjGradARB" | "texture2DRectProjGradARB"
            | "shadow2DProjGradARB" | "shadow1DProjGradARB" | "shadow2DRectProjGradARB" | "texture2DProjGradEXT" | "textureProjGradOffset" => {
                let lod = name.contains("Lod");
                let grad = name.contains("Grad");
                let has_offset = name.ends_with("Offset");
                let needed = match (grad, lod) {
                    (true, _) => 4 + usize::from(has_offset),
                    (_, true) => 3 + usize::from(has_offset),
                    _ => 2 + usize::from(has_offset),
                };
                if args.len() < needed {
                    return Err(format!("'{name}': takes at least {needed} arguments"));
                }
                let mut coord = self.convert(&coord, Base::Float);
                if name.contains("Proj") {
                    let n = coord.ty.size();
                    if n < 2 {
                        return Err(format!("'{name}': bad coordinate {}", coord.ty.name()));
                    }
                    let q = coord.component(n - 1);
                    let d = self.op(op::DIV, coord.ty.clone(), &[&coord, &q.widen(n)]);
                    coord = d.swizzle(&(0..n - 1).collect::<Vec<u8>>());
                }
                // textureOffset / textureProjOffset(s, P, offset [, bias]).
                let bias_at = if has_offset { 3 } else { 2 };
                let bias = !lod && !grad && args.len() > bias_at;
                let offset_at = if grad { 4 } else if lod { 3 } else { 2 };
                let t = self.tmp(vec4.clone());
                let c_op = self.src(&coord);
                let reference = (kind == SamplerKind::Shadow).then(|| coord.component(coord.ty.size().max(1) - 1));
                let code;
                let mut ops = vec![self.dst(&t, 0xF), c_op, resource, sampler];
                if grad {
                    let dx = self.convert(&args[2], Base::Float);
                    let dy = self.convert(&args[3], Base::Float);
                    if !dx.ty.is_vector() || !dy.ty.is_vector() {
                        return Err(format!("'{name}': bad gradients"));
                    }
                    let dx = dx.swizzle(&(0..dx.ty.size().clamp(1, 4)).collect::<Vec<u8>>());
                    let dy = dy.swizzle(&(0..dy.ty.size().clamp(1, 4)).collect::<Vec<u8>>());
                    ops.push(self.src(&dx));
                    ops.push(self.src(&dy));
                    if let Some(r) = &reference {
                        ops.push(self.src(r));
                    }
                    code = op::SAMPLE_D;
                } else if lod {
                    let l = self.convert(&args[2], Base::Float);
                    ops.push(self.src(&l));
                    if let Some(r) = &reference {
                        ops.push(self.src(r));
                    }
                    code = op::SAMPLE_L;
                } else if bias {
                    let b = self.convert(&args[bias_at], Base::Float);
                    ops.push(self.src(&b));
                    if let Some(r) = &reference {
                        ops.push(self.src(r));
                    }
                    code = op::SAMPLE_B;
                } else if let Some(r) = &reference {
                    ops.push(self.src(r));
                    code = op::SAMPLE_C;
                } else {
                    code = op::SAMPLE;
                }
                let at = self.emit_full(code, false, 0, &ops);
                if has_offset {
                    self.program.instructions[at].offset = texel_offset(args.get(offset_at));
                }
                if kind == SamplerKind::Shadow && !name.starts_with("shadow") {
                    return Ok(t.component(0));
                }
                if kind.integer() {
                    let mut v = t;
                    v.ty = Type::Vec(Base::Int, 4);
                    return Ok(v);
                }
                Ok(t)
            }
            "textureGather" | "textureGatherOffset" => {
                let with_offset = name == "textureGatherOffset";
                let shadow = kind == SamplerKind::Shadow;
                let min_args = 2 + usize::from(with_offset) + usize::from(shadow);
                let max_args = if shadow { min_args } else { min_args + 1 };
                if !(min_args..=max_args).contains(&args.len()) {
                    return Err(format!("'{name}': bad argument count"));
                }
                let coord = self.convert(&coord, Base::Float);
                let offset_arg = match (with_offset, shadow) {
                    (true, false) => Some(&args[2]),
                    (true, true) => Some(&args[3]),
                    _ => None,
                };
                let comp_arg = if shadow { None } else { args.get(2 + usize::from(with_offset)) };
                if let Some(c) = comp_arg {
                    if !matches!(c.ty, Type::Vec(Base::Int | Base::Uint, 1)) {
                        return Err(format!("'{name}': component must be an integer"));
                    }
                    if c.is_imm() && c.modifier == 0 && !(0..=3).contains(&(c.imm[c.swz[0] as usize & 3] as i32)) {
                        return Err(format!("'{name}': component out of range"));
                    }
                }
                let imm_offset = offset_arg.is_none_or(|o| o.is_imm() && o.modifier == 0 && matches!(o.ty, Type::Vec(Base::Int, 1..=3)));
                let offset_val = match (imm_offset, offset_arg) {
                    (false, Some(o)) => Some(self.convert(o, Base::Int)),
                    _ => None,
                };
                let ref_val = shadow.then(|| self.convert(&args[2], Base::Float));
                let emit_channel = |g: &mut Self, ch: u8| -> Val {
                    let t = g.tmp(vec4.clone());
                    let mut s_op = sampler;
                    s_op.swizzle = [ch; 4];
                    let mut ops = vec![g.dst(&t, 0xF), g.src(&coord)];
                    if let Some(o) = &offset_val {
                        ops.push(g.src(o));
                    }
                    ops.extend([resource, s_op]);
                    if let Some(r) = &ref_val {
                        ops.push(g.src(r));
                    }
                    let code = match (imm_offset, shadow) {
                        (true, false) => op::GATHER4,
                        (true, true) => op::GATHER4_C,
                        (false, false) => op::GATHER4_PO,
                        (false, true) => op::GATHER4_PO_C,
                    };
                    let at = g.emit_full(code, false, 0, &ops);
                    if imm_offset {
                        g.program.instructions[at].offset = texel_offset(offset_arg);
                    }
                    t
                };
                let mut t = match comp_arg {
                    None => emit_channel(self, 0),
                    Some(c) if c.is_imm() && c.modifier == 0 => emit_channel(self, (c.imm[c.swz[0] as usize & 3] & 3) as u8),
                    Some(c) => {
                        let c = self.convert(c, Base::Int);
                        let mut out = emit_channel(self, 0);
                        for ch in 1..4u8 {
                            let next = emit_channel(self, ch);
                            let hit = self.op(op::IEQ, BOOL, &[&c, &Val::int(i32::from(ch))]);
                            out = self.op(op::MOVC, vec4.clone(), &[&hit.widen(4), &next, &out]);
                        }
                        out
                    }
                };
                if kind.integer() {
                    t.ty = Type::Vec(Base::Int, 4);
                }
                Ok(t)
            }
            "texelFetch" | "texelFetchOffset" => {
                let c = self.convert(&coord, Base::Int);
                let at = self.tmp(Type::Vec(Base::Int, 4));
                let n = c.ty.size().min(3);
                self.mov_into(&at.swizzle(&(0..n).collect::<Vec<u8>>()), &c);
                // The third argument: the mip level, or a multisample
                // texture's sample (its only level is 0); either goes in
                // the fourth coordinate.
                let lod = match args.get(2) {
                    Some(l) => self.convert(l, Base::Int),
                    _ => Val::int(0),
                };
                self.mov_into(&at.component(3), &lod);
                let mut t = self.tmp(vec4);
                let ops = [self.dst(&t, 0xF), self.src(&at), resource];
                let ld = self.emit_full(op::LD, false, 0, &ops);
                // texelFetchOffset(s, P, lod, offset).
                if name == "texelFetchOffset" {
                    self.program.instructions[ld].offset = texel_offset(args.get(3));
                }
                // An integer sampler's texels are its integers.
                if kind.integer() {
                    t.ty = Type::Vec(Base::Int, 4);
                }
                Ok(t)
            }
            "textureSize" => {
                // ivec2 mostly; int for 1D, ivec3 for 3D and 2D arrays.
                let n: u8 = match kind {
                    SamplerKind::D1 | SamplerKind::Buffer | SamplerKind::BufferInteger => 1,
                    SamplerKind::D3 | SamplerKind::Array2 | SamplerKind::MsArray => 3,
                    _ => 2,
                };
                let lod = self.convert(&coord, Base::Int);
                let t = self.tmp(Type::Vec(Base::Int, n));
                let ops = [self.dst(&t, (1u8 << n) - 1), self.src(&lod), resource];
                self.emit_full(op::RESINFO, false, 2, &ops);
                Ok(t)
            }
            _ => Err(format!("'{name}': no such function")),
        }
    }

    // ── Statements ───────────────────────────────────────────────────

    fn statement(&mut self, s: &Stmt) -> R<()> {
        match s {
            Stmt::Decl(decls) => {
                for d in decls {
                    self.declare_local(d).map_err(|e| format!("{}: {e}", d.line))?;
                }
            }
            Stmt::Expr(e) => {
                self.rvalue(e)?;
            }
            Stmt::Block(stmts) => {
                self.scopes.push(HashMap::new());
                for s in stmts {
                    self.statement(s)?;
                }
                self.scopes.pop();
            }
            Stmt::If(c, then, otherwise) => {
                let c = self.rvalue(c)?;
                let c = self.coerce(&c, &BOOL, false)?;
                self.emit_full(op::IF, true, 0, &[self.src(&c)]);
                self.scoped(then)?;
                if let Some(o) = otherwise {
                    self.emit(op::ELSE, &[]);
                    self.scoped(o)?;
                }
                self.emit(op::ENDIF, &[]);
            }
            Stmt::For(init, cond, step, body) => {
                self.scopes.push(HashMap::new());
                if let Some(init) = init {
                    self.statement(init)?;
                }
                let continues = has_continue(body);
                let first = if step.is_some() && continues {
                    let f = self.tmp(BOOL);
                    self.mov_into(&f, &Val::imm(BOOL, [TRUE; 4]));
                    Some(f)
                } else {
                    None
                };
                self.emit(op::LOOP, &[]);
                if let (Some(f), Some(step)) = (&first, step) {
                    // The step, except before the first iteration (so that
                    // `continue`, which goes back to the loop's start, runs it).
                    self.emit_full(op::IF, false, 0, &[self.src(f)]);
                    self.rvalue(step)?;
                    self.emit(op::ENDIF, &[]);
                    self.mov_into(f, &Val::imm(BOOL, [0; 4]));
                }
                if let Some(c) = cond {
                    let c = self.rvalue(c)?;
                    let c = self.coerce(&c, &BOOL, false)?;
                    self.emit_full(op::BREAKC, false, 0, &[self.src(&c)]);
                }
                self.scoped(body)?;
                if let (None, Some(step)) = (&first, step) {
                    self.rvalue(step)?;
                }
                self.emit(op::ENDLOOP, &[]);
                self.scopes.pop();
            }
            Stmt::While(c, body) => {
                self.emit(op::LOOP, &[]);
                let c = self.rvalue(c)?;
                let c = self.coerce(&c, &BOOL, false)?;
                self.emit_full(op::BREAKC, false, 0, &[self.src(&c)]);
                self.scoped(body)?;
                self.emit(op::ENDLOOP, &[]);
            }
            Stmt::DoWhile(body, c) => {
                let f = self.tmp(BOOL);
                self.mov_into(&f, &Val::imm(BOOL, [TRUE; 4]));
                self.emit(op::LOOP, &[]);
                self.emit_full(op::IF, false, 0, &[self.src(&f)]);
                let cv = self.rvalue(c)?;
                let cv = self.coerce(&cv, &BOOL, false)?;
                self.emit_full(op::BREAKC, false, 0, &[self.src(&cv)]);
                self.emit(op::ENDIF, &[]);
                self.mov_into(&f, &Val::imm(BOOL, [0; 4]));
                self.scoped(body)?;
                self.emit(op::ENDLOOP, &[]);
            }
            Stmt::Switch(v, body) => {
                let v = self.rvalue(v)?;
                let v = self.convert(&v, Base::Int);
                self.emit(op::SWITCH, &[self.src(&v)]);
                self.scopes.push(HashMap::new());
                for s in body {
                    self.statement(s)?;
                }
                self.scopes.pop();
                self.emit(op::ENDSWITCH, &[]);
            }
            Stmt::Case(e) => {
                let value = self.const_int(e).ok_or("case label is not a constant")?;
                self.emit(op::CASE, &[self.src(&Val::int(value as i32))]);
            }
            Stmt::Default => self.emit(op::DEFAULT, &[]),
            Stmt::Return(value) => {
                match (&self.ret, value) {
                    (Some(Some(ret)), Some(e)) => {
                        let ret = ret.clone();
                        let v = self.rvalue(e)?;
                        let v = self.coerce(&v, &ret.ty, false)?;
                        self.copy(&ret, &v);
                    }
                    (_, Some(e)) => {
                        self.rvalue(e)?;
                    }
                    _ => {}
                }
                self.emit(op::RET, &[]);
            }
            Stmt::Break => self.emit(op::BREAK, &[]),
            Stmt::Continue => self.emit(op::CONTINUE, &[]),
            Stmt::Discard => {
                if self.stage != StageKind::Fragment {
                    return Err("discard is for fragment shaders".into());
                }
                self.uses_discard = true;
                self.emit_full(op::DISCARD, true, 0, &[self.src(&Val::imm(BOOL, [TRUE; 4]))]);
            }
            Stmt::Empty => {}
        }
        Ok(())
    }

    fn scoped(&mut self, s: &Stmt) -> R<()> {
        self.scopes.push(HashMap::new());
        let r = self.statement(s);
        self.scopes.pop();
        r
    }
}

/// Whether a `continue` in `s` belongs to the enclosing loop.
fn has_continue(s: &Stmt) -> bool {
    match s {
        Stmt::Continue => true,
        Stmt::Block(b) | Stmt::Switch(_, b) => b.iter().any(has_continue),
        Stmt::If(_, a, b) => has_continue(a) || b.as_deref().is_some_and(has_continue),
        _ => false,
    }
}

/// An expression without calls or assignments (both branches of `?:` may
/// then be evaluated).
fn is_simple(e: &Expr) -> bool {
    match e {
        Expr::Int(..) | Expr::Float(_) | Expr::Bool(_) | Expr::Ident(_) => true,
        Expr::Field(b, _) => is_simple(b),
        Expr::Index(b, i) => is_simple(b) && is_simple(i),
        Expr::Unary(_, a) => is_simple(a),
        Expr::Binary(o, a, b) => !matches!(*o, "&&" | "||") && is_simple(a) && is_simple(b),
        _ => false,
    }
}

/// A swizzle's components (`xyzw`, `rgba` or `stpq`), within `n`.
fn swizzle_components(name: &str, n: u8) -> Option<Vec<u8>> {
    if name.is_empty() || name.len() > 4 {
        return None;
    }
    let sets = ["xyzw", "rgba", "stpq"];
    let set = sets.iter().find(|s| name.chars().all(|c| s.contains(c)))?;
    let comps: Vec<u8> = name.chars().map(|c| set.find(c).unwrap_or(0) as u8).collect();
    comps.iter().all(|c| *c < n).then_some(comps)
}

/// OpenGL's built-in constants (gl_MaxLights...).
fn builtin_constant(name: &str) -> Option<i64> {
    Some(match name {
        "gl_MaxLights" => 8,
        "gl_MaxClipPlanes" | "gl_MaxClipDistances" => 8,
        "gl_MaxTextureUnits" | "gl_MaxTextureCoords" => 8,
        "gl_MaxVertexAttribs" => 16,
        "gl_MaxVertexUniformComponents" | "gl_MaxFragmentUniformComponents" => 4096,
        "gl_MaxVaryingFloats" | "gl_MaxVaryingComponents" => 64,
        "gl_MaxVertexTextureImageUnits" | "gl_MaxCombinedTextureImageUnits" | "gl_MaxTextureImageUnits" => 16,
        "gl_MaxDrawBuffers" => 8,
        _ => return None,
    })
}

/// Translate one stage of a parsed shader. `layout` collects the
/// uniforms (shared by a program's stages); `frag_locations` are
/// glBindFragDataLocation's.
pub fn translate(
    stage: StageKind,
    version: u32,
    unit: &[External],
    layout: &mut Layout,
    frag_locations: &HashMap<String, u32>,
) -> R<StageCode> {
    let mut g = Gen {
        stage,
        version,
        layout,
        frag_locations,
        program: Program::default(),
        next_temp: 0,
        structs: HashMap::new(),
        globals: HashMap::new(),
        scopes: Vec::new(),
        consts: HashMap::new(),
        functions: Vec::new(),
        instances: Vec::new(),
        ret: None,
        inputs: Vec::new(),
        outputs: Vec::new(),
        next_input: 0,
        // A vertex or geometry shader's o0 is gl_Position.
        next_output: u32::from(stage != StageKind::Fragment),
        broadcast: false,
        writes_depth: false,
        uses_discard: false,
        primitives: geometry::Primitives::default(),
    };
    let _ = g.version;
    // A geometry shader's primitives size its inputs: first.
    if stage == StageKind::Geometry {
        for ext in unit {
            if let External::Layout(q) = ext {
                g.primitives.declare(q);
            }
        }
        g.primitives.check()?;
    }
    // Globals first (their initializers run before main), then main.
    for ext in unit {
        match ext {
            External::Struct(name, fields) => {
                let ty = g.struct_from(name, fields)?;
                if let Type::Struct(s) = ty {
                    g.structs.insert(name.clone(), s);
                }
            }
            External::Vars(decls) => {
                for d in decls {
                    if let Some(fields) = &d.ty.fields {
                        let ty = g.struct_from(&d.ty.name, fields)?;
                        if let Type::Struct(s) = ty {
                            g.structs.insert(d.ty.name.clone(), s);
                        }
                    }
                    g.declare_global(d).map_err(|e| format!("{}: {e}", d.line))?;
                }
            }
            External::Block(b) => g.declare_block(b)?,
            External::Function(f) => g.functions.push(f.clone()),
            External::Layout(_) => {}
        }
    }
    let main = g
        .functions
        .iter()
        .find(|f| f.name == "main" && f.body.is_some())
        .cloned()
        .ok_or("no main function")?;
    g.scopes.push(HashMap::new());
    for s in main.body.as_deref().unwrap_or(&[]) {
        g.statement(s)?;
    }
    g.scopes.pop();
    g.emit(op::RET, &[]);
    let mut done = 0;
    while done < g.instances.len() {
        g.function_body(done)?;
        done += 1;
    }
    let mut program = g.program;
    program.temp_count = g.next_temp;
    program.input_count = g.next_input;
    program.output_count = g.next_output.max(1);
    program.labels = vec![u32::MAX; g.instances.len()];
    for (index, ins) in program.instructions.iter().enumerate() {
        if ins.opcode == op::LABEL {
            let label = program.operands[ins.first as usize].index[0] as usize;
            program.labels[label] = index as u32;
        }
    }
    program.uses_discard = g.uses_discard;
    program.writes_depth = g.writes_depth;
    // Derivatives (and so implicit levels of detail) need the pixel's
    // neighbours run first, as DXBC's decoder marks them.
    program.uses_derivatives = stage == StageKind::Fragment
        && program.instructions.iter().any(|i| {
            matches!(i.opcode, op::DERIV_RTX | op::DERIV_RTY | op::DERIV_RTX_COARSE..=op::DERIV_RTY_FINE | op::SAMPLE | op::SAMPLE_C | op::SAMPLE_B | op::LOD)
        });
    if stage == StageKind::Geometry {
        program.input_primitive = g.primitives.input;
        program.output_topology = g.primitives.output;
        program.max_output_vertices = g.primitives.max_vertices;
    }
    let shader = Shader::assemble(
        match stage {
            StageKind::Vertex => Stage::Vertex,
            StageKind::Fragment => Stage::Pixel,
            StageKind::Geometry => Stage::Geometry,
        },
        program,
    )?;
    Ok(StageCode {
        stage,
        shader,
        inputs: g.inputs,
        outputs: g.outputs,
        broadcast: g.broadcast,
        writes_depth: g.writes_depth,
        uses_discard: g.uses_discard,
    })
}
