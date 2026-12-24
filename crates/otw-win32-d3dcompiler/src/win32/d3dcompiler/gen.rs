//! HLSL translated into DXBC: types checked as the tree is walked, every
//! function inlined where it is called (as fxc does, so a sampler index
//! passed down is a constant where the texture is sampled), values in
//! temporaries (r#), local arrays in indexable temporaries (x#), uniforms
//! in constant buffers read where they are (cb#[]), inputs and outputs in
//! v# and o# with their signatures.
//!
//! A value ([`Val`]) is where its components are: a register with a
//! swizzle, an immediate, components gathered from several registers, or
//! parts (matrix rows, array elements, struct fields); arrays in constant
//! buffers and indexable temporaries are read lazily, one element at a
//! time, so a large uniform array costs nothing until it is indexed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{collections::HashMap, rc::Rc};

use super::dxbc::{self, Element, Writer};
use super::phases;
use super::reflect;
use super::parse::{Expr, External, Function, Modifiers, Stmt, TemplateArg, TypeName, VarDecl};
use super::types::{
    cb_place, cb_size, numeric, packed_size, rw_dim, scalar_base, texture_dim, BufKind, Counter, FieldDef, StructDef, TexInfo, Ty, B, BOOL, FLOAT, INT,
    UINT,
};
use otw_shader::dxbc::{file, op, Instruction, Operand, Program, Relative, Stage};

mod optimize;
mod output;
mod program;
mod statements;
mod values;

pub(super) type R<T> = Result<T, String>;

pub(super) const TRUE: u32 = 0xFFFF_FFFF;
const ID: [u8; 4] = [0, 1, 2, 3];
/// The most scalars an array may hold in all: 1 Mi (its initialisers and
/// registers are made for each, #351).
const ARRAY_SCALARS_LARGEST: u32 = 1 << 20;

/// A register read or written: its file, indices ([register] for r#, v#
/// and o#; [slot, register] for cb# and x#), a relative index on the
/// register and the components by position.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Reg {
    pub file: u8,
    pub index: [u32; 2],
    pub rel: Option<Relative>,
    /// A control point's or vertex's index read from a register: `v[r0.x
    /// + 0][1]` (2D inputs of the geometry, hull and domain stages).
    pub vrel: Option<Relative>,
    pub swz: [u8; 4],
    pub modifier: u8,
}

/// Where aggregates in register-addressed storage are: constant buffers
/// (packed by HLSL's rules, offsets in bytes) or temporaries and
/// indexable temporaries (a register per vector, matrix row, element).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Mem {
    pub file: u8,
    /// cb or x# number (unused for r#).
    pub slot: u32,
    /// Bytes from the start (registers * 16 when not packed).
    pub byte: u32,
    pub rel: Option<Relative>,
    pub packed: bool,
    pub row_major: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum At {
    Reg(Reg),
    Imm([u32; 4]),
    /// A vector of components from different places (scalars).
    Gather(Vec<Val>),
    /// Matrix rows, array elements, struct fields.
    Parts(Vec<Val>),
    /// A matrix stored by columns: its column vectors.
    Columns(Vec<Val>),
    /// An array (or what holds one) in memory, read element by element.
    Lazy(Mem),
    /// One of several, by an index known when the program runs.
    Select(Box<Val>, Vec<Val>),
    /// A texture or sampler, by slot; an array of them by first slot.
    Object(u32),
    /// An array of textures or samplers indexed at run time: the index,
    /// the first slot and how many there are.
    ObjectSelect(Box<Val>, u32, u32),
    /// A place in a UAV, a buffer shader resource or group-shared memory,
    /// read and written by load and store instructions.
    Buf(Box<BufRef>),
    Void,
}

/// Where in a buffer (u#, t#) or group-shared memory (g#) a value is.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct BufRef {
    pub file: u8,
    pub slot: u32,
    pub addr: Addr,
    /// A group-shared array as a whole: indexing it picks a structure.
    pub whole: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Addr {
    /// Integer coordinates of a typed UAV.
    Typed(Val),
    /// Structure `index`, byte `byte` of it.
    Structured(Val, Val),
    /// A byte address.
    Raw(Val),
}

/// A geometry shader's output stream: its outputs as a place, its
/// topology (D3D10_SB_PRIMITIVE_TOPOLOGY: 1 points, 3 line strip, 5
/// triangle strip).
#[derive(Clone, Debug)]
struct OutStream {
    place: Val,
    topology: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Val {
    pub ty: Ty,
    pub at: At,
}

impl Val {
    pub fn imm(ty: Ty, v: [u32; 4]) -> Val {
        Val { ty, at: At::Imm(v) }
    }

    pub fn float(v: f32) -> Val {
        Val::imm(FLOAT, [v.to_bits(); 4])
    }

    pub fn int(v: i32) -> Val {
        Val::imm(INT, [v as u32; 4])
    }

    pub fn uint(v: u32) -> Val {
        Val::imm(UINT, [v; 4])
    }

    pub fn void() -> Val {
        Val { ty: Ty::Void, at: At::Void }
    }

    pub fn reg(ty: Ty, file: u8, index: [u32; 2]) -> Val {
        Val { ty, at: At::Reg(Reg { file, index, rel: None, vrel: None, swz: ID, modifier: 0 }) }
    }

    pub fn as_imm(&self) -> Option<[u32; 4]> {
        match self.at {
            At::Imm(v) => Some(v),
            _ => None,
        }
    }

    /// The value as another type, the same bits (asfloat, asint...).
    pub fn retyped(&self, ty: Ty) -> Val {
        Val { ty, at: self.at.clone() }
    }
}

/// A variable: where it is, and whether it may be written.
#[derive(Clone, Debug)]
struct Var {
    val: Val,
}

/// A loop or switch being generated: what `continue` does first, and
/// what `break` leaves.
#[derive(Clone, Debug)]
enum Flow {
    Loop { step: Option<Expr>, cond_at_end: Option<Expr> },
    Switch,
}

/// A function being inlined: where its value goes, and the flag its
/// early returns set.
#[derive(Clone, Debug)]
struct Frame {
    ret: Option<Val>,
    returned: Option<Val>,
    /// The flow open when the function started (its loops are above it).
    flow_depth: usize,
}

/// A stage's input or output element as assigned.
#[derive(Clone, Debug)]
struct Io {
    semantic: String,
    index: u32,
    system_value: u32,
    base: B,
    comps: u8,
    register: u32,
    /// The components it has in its register (.x first, unless packed
    /// beside others: patch constants).
    mask: u8,
    interpolation: u32,
    /// A geometry shader output's stream.
    stream: u32,
}

/// Patch constants placed in registers as fxc places them (and
/// vkd3d-shader after it, `allocate_register`): an element goes to the
/// register with the most free components that has room for it (the
/// first such), in its lowest free components, else to a new register;
/// an element that must be aligned (an array's or a matrix's, a struct's
/// first field, a triangle's inside factor) needs a register of its own
/// at .x, though others may share its free components later.
#[derive(Clone, Debug, Default)]
pub(super) struct Packer {
    taken: Vec<(u32, u8)>,
    registers: u32,
}

impl Packer {
    /// A register and the components for `size` of them.
    pub fn place(&mut self, size: u8, align: bool) -> (u32, u8) {
        let size = size.clamp(1, 4);
        let required = if align { 4 } else { size };
        for want in (required..=4).rev() {
            for r in 0..self.registers {
                let free = self.taken.iter().filter(|t| t.0 == r).fold(0xFu8, |m, t| m & !t.1);
                if free.count_ones() >= u32::from(want) {
                    // The first `size` free components.
                    let mut m = 0u8;
                    for c in 0..4 {
                        if free & (1 << c) != 0 && m.count_ones() < u32::from(size) {
                            m |= 1 << c;
                        }
                    }
                    self.taken.push((r, m));
                    return (r, m);
                }
            }
        }
        let r = self.registers;
        self.registers += 1;
        self.taken.push((r, mask(size)));
        (r, mask(size))
    }
}

/// A register's value seen through a component mask (a packed element's
/// components in order).
fn masked_reg(ty: Ty, f: u8, register: u32, m: u8) -> Val {
    let mut swz = [0u8; 4];
    let comps: Vec<u8> = (0..4).filter(|c| m & (1 << c) != 0).collect();
    for (i, s) in swz.iter_mut().enumerate() {
        *s = comps.get(i).or(comps.last()).copied().unwrap_or(0);
    }
    Val { ty, at: At::Reg(Reg { file: f, index: [register, 0], rel: None, vrel: None, swz, modifier: 0 }) }
}

/// Where an entry's inputs are read from: a register file of inputs
/// (v#, or a hull or domain shader's vicp#), a domain shader's patch
/// constants (vpc#), or a patch constant function's output control
/// points (vocp#, the control point phase's outputs).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    Inputs(u8),
    Patch,
    ControlOutputs,
}

/// A hull or domain shader's tessellation: domain (1 isoline, 2 tri, 3
/// quad), partitioning (1 integer, 2 pow2, 3 fractional odd, 4
/// fractional even), output primitive (1 point, 2 line, 3 triangle cw, 4
/// triangle ccw), control points in and out, the largest factor.
#[derive(Clone, Debug, Default)]
struct Tess {
    domain: u32,
    partitioning: u32,
    output_primitive: u32,
    input_points: u32,
    output_points: u32,
    max_factor: Option<f32>,
    /// The patch constant function took the output control points.
    reads_output_patch: bool,
    /// The patch constant function is being generated (the fork phase).
    fork: bool,
    /// Where the control point phase ends, its system value inputs and
    /// its temporaries (each phase has its own).
    control_point_phase: Option<(usize, Vec<(u8, u8)>, u32)>,
}

pub(super) struct Gen {
    pub stage: Stage,
    pub major: u32,
    pub program: Program,
    next_temp: u32,
    max_temp: u32,
    pub indexable: Vec<u32>,
    structs: HashMap<String, Rc<StructDef>>,
    typedefs: HashMap<String, (TypeName, Vec<Option<Expr>>)>,
    functions: Vec<Rc<Function>>,
    globals: HashMap<String, Var>,
    scopes: Vec<HashMap<String, Var>>,
    flow: Vec<Flow>,
    frames: Vec<Frame>,
    /// Constant buffers: slot, size in registers, dynamically indexed.
    pub cbuffers: Vec<(u32, u32, bool)>,
    /// Textures: slot, kind; samplers: slot, comparison.
    pub textures: Vec<(u32, TexInfo)>,
    pub samplers: Vec<(u32, bool)>,
    inputs: Vec<Io>,
    outputs: Vec<Io>,
    pub writes_depth: bool,
    /// Static globals with their initializers, in order.
    statics: Vec<(Val, Option<Expr>)>,
    depth: u32,
    /// UAVs (u#): slot and kind.
    pub uavs: Vec<(u32, BufKind)>,
    /// Structured (stride) and raw (0) buffer shader resources (t#).
    pub buffers: Vec<(u32, u32)>,
    /// Group-shared memory, g# by position: (stride, count).
    pub shared: Vec<(u32, u32)>,
    /// A compute shader's `[numthreads]`.
    pub thread_group: Option<[u32; 3]>,
    /// A compute or geometry shader's system value inputs read (vThreadID,
    /// vPrim, ...): their register files and components.
    special_inputs: Vec<(u8, u8)>,
    /// A geometry shader's input primitive (D3D10_SB_PRIMITIVE: 1 point,
    /// 2 line, 3 triangle, 6 line with adjacency, 7 triangle with
    /// adjacency) and vertices per primitive.
    gs_input: Option<(u32, u32)>,
    gs_max_vertices: u32,
    gs_instances: u32,
    streams: Vec<OutStream>,
    source: Source,
    tess: Tess,
    /// A domain shader's patch constants (vpc#).
    patch: Vec<Io>,
    /// A hull shader's output control points (its control point phase's
    /// outputs; `outputs` are then its patch constants).
    control_outputs: Vec<Io>,
    /// Where patch constants go (a hull shader's outputs, a domain
    /// shader's inputs), and whether the next one placed must be aligned.
    packer: Packer,
    align: bool,
    /// The functions being inlined, innermost last.
    inlining: Vec<Rc<Function>>,
    /// The compile flags (D3DCOMPILE_*), for the reflection.
    pub flags: u32,
    /// What D3DReflect reads (the RDEF chunk): constant buffers with
    /// their slots, and the resources bound.
    rdef_cbuffers: Vec<(u32, reflect::CBuffer)>,
    rdef_bindings: Vec<reflect::BoundResource>,
    /// Constant buffers bound where the program said (`register(b#)`):
    /// D3D_SIF_USERPACKED in their binding.
    user_packed_cbuffers: Vec<u32>,
    /// A pixel shader's `[earlydepthstencil]`.
    early_depth: bool,
}

pub(super) fn mask(n: u8) -> u8 {
    ((1u16 << n.min(4)) - 1) as u8
}

fn null() -> Operand {
    Operand { file: file::NULL, mask: 0, swizzle: ID, modifier: 0, dims: 0, index: [0; 3], relative: [None; 3], value: [0; 4] }
}

pub(super) fn err<T>(text: impl Into<String>) -> R<T> {
    Err(format!("error X3000: {}", text.into()))
}

/// Split `TEXCOORD12` into ("TEXCOORD", 12).
pub(super) fn split_semantic(s: &str) -> (String, u32) {
    let digits = s.len() - s.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (name, number) = s.split_at(s.len() - digits);
    (name.to_owned(), number.parse().unwrap_or(0))
}

impl Gen {
    pub fn new(stage: Stage, major: u32) -> Gen {
        Gen {
            stage,
            major,
            program: Program::default(),
            next_temp: 0,
            max_temp: 0,
            indexable: Vec::new(),
            structs: HashMap::new(),
            typedefs: HashMap::new(),
            functions: Vec::new(),
            globals: HashMap::new(),
            scopes: Vec::new(),
            flow: Vec::new(),
            frames: Vec::new(),
            cbuffers: Vec::new(),
            textures: Vec::new(),
            samplers: Vec::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            writes_depth: false,
            statics: Vec::new(),
            depth: 0,
            uavs: Vec::new(),
            buffers: Vec::new(),
            shared: Vec::new(),
            thread_group: None,
            flags: 0,
            rdef_cbuffers: Vec::new(),
            rdef_bindings: Vec::new(),
            user_packed_cbuffers: Vec::new(),
            early_depth: false,
            special_inputs: Vec::new(),
            gs_input: None,
            gs_max_vertices: 0,
            gs_instances: 0,
            streams: Vec::new(),
            source: Source::Inputs(file::INPUT),
            tess: Tess::default(),
            patch: Vec::new(),
            control_outputs: Vec::new(),
            packer: Packer::default(),
            align: false,
            inlining: Vec::new(),
        }
    }

    // ── Emitting ──────────────────────────────────────────────────────

    pub fn emit_full(&mut self, opcode: u16, saturate: bool, nonzero: bool, ops: &[Operand]) -> usize {
        let first = self.program.operands.len() as u32;
        self.program.operands.extend_from_slice(ops);
        self.program.instructions.push(Instruction {
            opcode,
            saturate,
            nonzero,
            return_type: 0,
            offset: [0; 3],
            first,
            count: ops.len() as u8,
            target: 0,
        });
        self.program.instructions.len() - 1
    }

    pub fn emit(&mut self, opcode: u16, ops: &[Operand]) -> usize {
        self.emit_full(opcode, false, false, ops)
    }

    pub fn temp(&mut self, regs: u32) -> u32 {
        let r = self.next_temp;
        self.next_temp += regs.max(1);
        self.max_temp = self.max_temp.max(self.next_temp);
        r
    }

    /// A new temporary value of `ty` (registers by the temp layout).
    pub fn tmp(&mut self, ty: &Ty) -> Val {
        match ty {
            Ty::Scalar(_) | Ty::Vector(..) => {
                let r = self.temp(1);
                Val::reg(ty.clone(), file::TEMP, [r, 0])
            }
            Ty::Array(..) => {
                // Arrays: an indexable temporary of their own.
                let x = self.indexable.len() as u32;
                self.indexable.push(ty.regs().max(1));
                Val { ty: ty.clone(), at: At::Lazy(Mem { file: file::INDEXABLE_TEMP, slot: x, byte: 0, rel: None, packed: false, row_major: true }) }
            }
            _ => {
                let r = self.temp(ty.regs());
                self.from_mem(ty, Mem { file: file::TEMP, slot: 0, byte: r * 16, rel: None, packed: false, row_major: true })
            }
        }
    }

    /// The value of `ty` at `mem`.
    pub fn from_mem(&self, ty: &Ty, mem: Mem) -> Val {
        let vector = |n: u8, b: B, m: &Mem| {
            let comp = ((m.byte % 16) / 4) as u8;
            let index = if m.file == file::CONSTANT_BUFFER || m.file == file::INDEXABLE_TEMP { [m.slot, m.byte / 16] } else { [m.byte / 16, 0] };
            let mut swz = [0u8; 4];
            for (i, s) in swz.iter_mut().enumerate() {
                *s = (comp + (i as u8).min(n.saturating_sub(1))).min(3);
            }
            Val { ty: Ty::vec(b, n), at: At::Reg(Reg { file: m.file, index, rel: m.rel, vrel: None, swz, modifier: 0 }) }
        };
        match ty {
            Ty::Scalar(b) => vector(1, *b, &mem).retyped(ty.clone()),
            Ty::Vector(b, n) => vector(*n, *b, &mem),
            Ty::Matrix(b, r, c) => {
                if mem.packed && !mem.row_major {
                    let cols = (0..*c).map(|j| vector(*r, *b, &Mem { byte: mem.byte + 16 * u32::from(j), ..mem })).collect();
                    Val { ty: ty.clone(), at: At::Columns(cols) }
                } else {
                    let rows = (0..*r).map(|i| vector(*c, *b, &Mem { byte: mem.byte + 16 * u32::from(i), ..mem })).collect();
                    Val { ty: ty.clone(), at: At::Parts(rows) }
                }
            }
            Ty::Array(..) => Val { ty: ty.clone(), at: At::Lazy(mem) },
            Ty::Struct(s) => {
                let mut parts = Vec::new();
                let mut at = mem.byte;
                for f in &s.fields {
                    let row_major = mem.row_major || f.row_major;
                    if mem.packed {
                        at = cb_place(at, &f.ty, row_major);
                        parts.push(self.from_mem(&f.ty, Mem { byte: at, row_major, ..mem }));
                        at += cb_size(&f.ty, row_major);
                    } else {
                        parts.push(self.from_mem(&f.ty, Mem { byte: at, ..mem }));
                        at += 16 * f.ty.regs();
                    }
                }
                Val { ty: ty.clone(), at: At::Parts(parts) }
            }
            _ => Val::void(),
        }
    }

    fn location(&self, r: &Reg) -> Operand {
        let mut o = Operand { file: r.file, mask: 0xF, swizzle: r.swz, modifier: r.modifier, dims: 1, index: [0; 3], relative: [None; 3], value: [0; 4] };
        match r.file {
            file::CONSTANT_BUFFER | file::INDEXABLE_TEMP => {
                o.dims = 2;
                o.index = [r.index[0], r.index[1], 0];
                o.relative[1] = r.rel;
            }
            file::OUTPUT_DEPTH
            | file::NULL
            | file::INPUT_PRIMITIVEID
            | file::INPUT_THREAD_ID
            | file::INPUT_THREAD_GROUP_ID
            | file::INPUT_THREAD_ID_IN_GROUP
            | file::INPUT_THREAD_ID_IN_GROUP_FLATTENED
            | file::INPUT_GS_INSTANCE_ID
            | file::OUTPUT_CONTROL_POINT_ID
            | file::INPUT_DOMAIN_POINT
            | file::INPUT_FORK_INSTANCE_ID
            | file::INPUT_JOIN_INSTANCE_ID => o.dims = 0,
            // A geometry or hull shader's inputs: v[vertex][register];
            // control points: vicp[point][register], vocp[point][register].
            file::INPUT_CONTROL_POINT | file::OUTPUT_CONTROL_POINT => {
                o.dims = 2;
                o.index = [r.index[1], r.index[0], 0];
                o.relative = [r.vrel, r.rel, None];
            }
            file::INPUT if matches!(self.stage, Stage::Geometry | Stage::Hull) => {
                o.dims = 2;
                o.index = [r.index[1], r.index[0], 0];
                o.relative = [r.vrel, r.rel, None];
            }
            _ => {
                o.index = [r.index[0], 0, 0];
                o.relative[0] = r.rel;
            }
        }
        o
    }

    /// A source operand reading `v` (one register's worth): component i
    /// of the operand is the value's component i (a scalar is repeated).
    pub fn src(&mut self, v: &Val) -> R<Operand> {
        let n = v.ty.comps().max(1) as usize;
        match &v.at {
            At::Imm(bits) => {
                let mut value = [0u32; 4];
                for (i, slot) in value.iter_mut().enumerate() {
                    *slot = bits[i.min(n - 1)];
                }
                Ok(Operand { file: file::IMMEDIATE32, mask: 0xF, swizzle: ID, modifier: 0, dims: 0, index: [0; 3], relative: [None; 3], value })
            }
            At::Reg(r) => {
                let mut o = self.location(r);
                for i in 0..4 {
                    o.swizzle[i] = r.swz[i.min(n - 1)];
                }
                Ok(o)
            }
            At::Gather(_) | At::Select(..) | At::Buf(_) => {
                let t = self.materialize(v)?;
                self.src(&t)
            }
            _ => err(format!("a {} used as a value", v.ty.name())),
        }
    }

    /// A destination operand writing `v`'s components (a register).
    pub fn dst(&self, v: &Val) -> R<Operand> {
        match &v.at {
            At::Reg(r) => {
                if !matches!(r.file, file::TEMP | file::OUTPUT | file::INDEXABLE_TEMP | file::OUTPUT_DEPTH) {
                    return err("assignment to a read-only value");
                }
                let mut o = self.location(r);
                o.swizzle = ID;
                o.modifier = 0;
                let n = v.ty.comps().max(1) as usize;
                let mut m = 0u8;
                for i in 0..n {
                    m |= 1 << (r.swz[i] & 3);
                }
                o.mask = if r.file == file::OUTPUT_DEPTH { 1 } else { m };
                Ok(o)
            }
            _ => err("not an l-value"),
        }
    }

    /// `opcode` into a new temporary of `ty` (a scalar or vector), its
    /// sources lined up with the result's components.
    pub fn op(&mut self, opcode: u16, ty: Ty, args: &[&Val]) -> R<Val> {
        self.op_sat(opcode, false, ty, args)
    }

    pub fn op_sat(&mut self, opcode: u16, saturate: bool, ty: Ty, args: &[&Val]) -> R<Val> {
        let t = self.tmp(&ty);
        let mut ops = vec![self.dst(&t)?];
        for a in args {
            let a = self.widen(a, ty.comps().max(1))?;
            ops.push(self.src(&a)?);
        }
        self.emit_full(opcode, saturate, false, &ops);
        Ok(t)
    }

    /// Two-result instructions (udiv, imul): one of the results.
    pub fn op2(&mut self, opcode: u16, ty: Ty, first: bool, args: &[&Val]) -> R<Val> {
        let t = self.tmp(&ty);
        let d = self.dst(&t)?;
        let mut ops = if first { vec![d, null()] } else { vec![null(), d] };
        for a in args {
            let a = self.widen(a, ty.comps().max(1))?;
            ops.push(self.src(&a)?);
        }
        self.emit(opcode, &ops);
        Ok(t)
    }

    /// A scalar as `n` components (a vector stays as it is).
    pub fn widen(&mut self, v: &Val, n: u8) -> R<Val> {
        if v.ty.comps() == 1 && n > 1 {
            let b = v.ty.base().unwrap_or(B::Float);
            return Ok(match &v.at {
                At::Imm(bits) => Val::imm(Ty::Vector(b, n), [bits[0]; 4]),
                At::Reg(r) => {
                    let mut r = r.clone();
                    r.swz = [r.swz[0]; 4];
                    Val { ty: Ty::Vector(b, n), at: At::Reg(r) }
                }
                _ => {
                    let m = self.materialize(v)?;
                    return self.widen(&m, n);
                }
            });
        }
        Ok(v.clone())
    }

    /// A scalar or vector value in one register or an immediate.
    pub fn materialize(&mut self, v: &Val) -> R<Val> {
        match &v.at {
            At::Reg(_) | At::Imm(_) => Ok(v.clone()),
            At::Gather(parts) => {
                if let Some(bits) = parts.iter().map(|p| p.as_imm().map(|b| b[0])).collect::<Option<Vec<u32>>>() {
                    let mut out = [0u32; 4];
                    for (i, b) in bits.iter().enumerate().take(4) {
                        out[i] = *b;
                    }
                    return Ok(Val::imm(v.ty.clone(), out));
                }
                let t = self.tmp(&v.ty);
                for (i, p) in parts.clone().iter().enumerate() {
                    let to = self.component(&t, i as u8)?;
                    self.store(&to, p)?;
                }
                Ok(t)
            }
            At::Select(index, choices) => {
                // Each choice in turn, under its test.
                let t = self.tmp(&v.ty);
                let index = (**index).clone();
                for (k, choice) in choices.clone().iter().enumerate() {
                    let hit = self.op(op::IEQ, BOOL, &[&index, &Val::uint(k as u32)])?;
                    let s = self.src(&hit)?;
                    self.emit_full(op::IF, false, true, &[s]);
                    self.store(&t, choice)?;
                    self.emit(op::ENDIF, &[]);
                }
                Ok(t)
            }
            At::Buf(b) => {
                let b = (**b).clone();
                self.buf_load(&v.ty, &b)
            }
            _ => err(format!("a {} used as a value", v.ty.name())),
        }
    }

    /// Component `c` of a scalar or vector.
    pub fn component(&mut self, v: &Val, c: u8) -> R<Val> {
        self.swizzle(v, &[c])
    }

    /// Components `comps` of a scalar or vector, as a new view (a place
    /// when `v` is one).
    pub fn swizzle(&mut self, v: &Val, comps: &[u8]) -> R<Val> {
        let b = v.ty.base().unwrap_or(B::Float);
        let ty = Ty::vec(b, comps.len() as u8);
        let n = v.ty.comps().max(1);
        if comps.iter().any(|&c| c >= n) {
            return err(format!("invalid subscript on a {}", v.ty.name()));
        }
        Ok(match &v.at {
            At::Imm(bits) => {
                let mut out = [0u32; 4];
                for (i, &c) in comps.iter().enumerate() {
                    out[i] = bits[c as usize];
                }
                Val::imm(ty, out)
            }
            At::Reg(r) => {
                let mut r = r.clone();
                let old = r.swz;
                for (i, &c) in comps.iter().enumerate() {
                    r.swz[i] = old[c as usize];
                }
                for i in comps.len()..4 {
                    r.swz[i] = r.swz[comps.len() - 1];
                }
                Val { ty, at: At::Reg(r) }
            }
            At::Gather(parts) => {
                let picked: Vec<Val> = comps.iter().map(|&c| parts[c as usize].clone()).collect();
                if picked.len() == 1 {
                    picked[0].clone()
                } else {
                    Val { ty, at: At::Gather(picked) }
                }
            }
            At::Select(index, choices) => {
                let mut out = Vec::new();
                for c in choices.clone() {
                    out.push(self.swizzle(&c, comps)?);
                }
                Val { ty, at: At::Select(index.clone(), out) }
            }
            At::Buf(b) => {
                // Components in order from one: a place further on in a
                // structured or raw buffer; others read first.
                let run = comps.windows(2).all(|w| w[1] == w[0] + 1);
                match &b.addr {
                    Addr::Structured(..) | Addr::Raw(_) if run => {
                        let mut b = (**b).clone();
                        let skip = Val::uint(4 * u32::from(comps[0]));
                        match &mut b.addr {
                            Addr::Structured(_, byte) | Addr::Raw(byte) => *byte = self.add_uint(byte, &skip)?,
                            Addr::Typed(_) => {}
                        }
                        Val { ty, at: At::Buf(Box::new(b)) }
                    }
                    _ => {
                        let m = self.materialize(v)?;
                        return self.swizzle(&m, comps);
                    }
                }
            }
            _ => return err("swizzle of a non-vector"),
        })
    }


    // ── Types ─────────────────────────────────────────────────────────

    pub fn resolve(&mut self, t: &TypeName) -> R<Ty> {
        let row_major = t.row_major;
        let _ = row_major;
        if let Some(ty) = numeric(&t.name) {
            return Ok(ty);
        }
        match t.name.as_str() {
            "void" => return Ok(Ty::Void),
            "string" => return Ok(Ty::String),
            "vector" => {
                let b = match t.args.first() {
                    Some(TemplateArg::Type(inner)) => scalar_base(&inner.name).ok_or("bad vector type")?,
                    None => B::Float,
                    _ => return err("bad vector type"),
                };
                let n = match t.args.get(1) {
                    Some(TemplateArg::Number(n)) => *n as u8,
                    _ => 4,
                };
                return Ok(Ty::vec(b, n));
            }
            "matrix" => {
                let b = match t.args.first() {
                    Some(TemplateArg::Type(inner)) => scalar_base(&inner.name).ok_or("bad matrix type")?,
                    None => B::Float,
                    _ => return err("bad matrix type"),
                };
                let r = match t.args.get(1) {
                    Some(TemplateArg::Number(n)) => *n as u8,
                    _ => 4,
                };
                let c = match t.args.get(2) {
                    Some(TemplateArg::Number(n)) => *n as u8,
                    _ => 4,
                };
                return Ok(Ty::Matrix(b, r, c));
            }
            "SamplerState" | "sampler" | "sampler2D" | "sampler3D" | "samplerCUBE" => return Ok(Ty::Sampler(false)),
            "SamplerComparisonState" => return Ok(Ty::Sampler(true)),
            _ => {}
        }
        match t.name.as_str() {
            "StructuredBuffer" | "RWStructuredBuffer" | "AppendStructuredBuffer" | "ConsumeStructuredBuffer" => {
                let inner = match t.args.first() {
                    Some(TemplateArg::Type(inner)) => self.resolve(inner)?,
                    _ => return err(format!("{} needs a structure type", t.name)),
                };
                if !matches!(inner, Ty::Scalar(_) | Ty::Vector(..) | Ty::Matrix(..) | Ty::Struct(_) | Ty::Array(..)) {
                    return err(format!("{} of a {}", t.name, inner.name()));
                }
                let counter = match t.name.as_str() {
                    "AppendStructuredBuffer" => Counter::Append,
                    "ConsumeStructuredBuffer" => Counter::Consume,
                    _ => Counter::None,
                };
                return Ok(Ty::Buf(t.name != "StructuredBuffer", Box::new(BufKind::Structured(inner, counter))));
            }
            "ByteAddressBuffer" => return Ok(Ty::Buf(false, Box::new(BufKind::Raw))),
            "RWByteAddressBuffer" => return Ok(Ty::Buf(true, Box::new(BufKind::Raw))),
            _ => {}
        }
        if let Some(dim) = rw_dim(&t.name) {
            let (ret, comps) = match t.args.first() {
                Some(TemplateArg::Type(inner)) => match numeric(&inner.name) {
                    Some(Ty::Scalar(b)) => (b, 1),
                    Some(Ty::Vector(b, n)) => (b, n),
                    _ => return err("bad texture type"),
                },
                _ => (B::Float, 4),
            };
            return Ok(Ty::Buf(true, Box::new(BufKind::Typed(TexInfo { dim, ret, comps }))));
        }
        if let Some(dim) = texture_dim(&t.name) {
            let (ret, comps) = match t.args.first() {
                Some(TemplateArg::Type(inner)) => match numeric(&inner.name) {
                    Some(Ty::Scalar(b)) => (b, 1),
                    Some(Ty::Vector(b, n)) => (b, n),
                    _ => return err("bad texture type"),
                },
                _ => (B::Float, 4),
            };
            return Ok(Ty::Texture(TexInfo { dim, ret, comps }));
        }
        if t.name == "InputPatch" || t.name == "OutputPatch" {
            // A patch's control points: an array of them.
            let inner = match t.args.first() {
                Some(TemplateArg::Type(inner)) => self.resolve(inner)?,
                _ => return err(format!("{} needs a control point type", t.name)),
            };
            let n = match t.args.get(1) {
                Some(TemplateArg::Number(n)) if (1..=32).contains(n) => *n as u32,
                _ => return err(format!("X3000: {} needs 1 to 32 control points", t.name)),
            };
            return Ok(Ty::Array(Box::new(inner), n));
        }
        if let Some(name) = ["PointStream", "LineStream", "TriangleStream"].iter().position(|s| *s == t.name) {
            let inner = match t.args.first() {
                Some(TemplateArg::Type(inner)) => self.resolve(inner)?,
                _ => return err("a stream needs a vertex type"),
            };
            return Ok(Ty::Stream(Box::new(inner), name as u8 + 1));
        }
        if let Some(s) = self.structs.get(&t.name) {
            return Ok(Ty::Struct(s.clone()));
        }
        if let Some((inner, arrays)) = self.typedefs.get(&t.name).cloned() {
            let base = self.resolve(&inner)?;
            return self.with_arrays(base, &arrays);
        }
        err(format!("unknown type '{}'", t.name))
    }

    pub fn with_arrays(&mut self, mut ty: Ty, arrays: &[Option<Expr>]) -> R<Ty> {
        for size in arrays.iter().rev() {
            let n = match size {
                Some(e) => {
                    // (fxc's limits: the sizes were any i64, cut to u32,
                    // and their product made in buffers, #351.)
                    let n = self.const_int(e)?;
                    if !(1..=65536).contains(&n) {
                        return err("X3059: array dimension must be between 1 and 65536");
                    }
                    n as u32
                }
                None => 0,
            };
            ty = Ty::Array(Box::new(ty), n);
            if ty.scalar_count() > ARRAY_SCALARS_LARGEST {
                return err("X3059: array dimension must be between 1 and 65536");
            }
        }
        Ok(ty)
    }

    /// An integer constant expression (array sizes, case labels).
    pub fn const_int(&mut self, e: &Expr) -> R<i64> {
        let v = self.expr(e)?;
        match (v.as_imm(), v.ty.base()) {
            (Some(bits), Some(B::Float)) => Ok(f32::from_bits(bits[0]) as i64),
            (Some(bits), Some(B::Uint)) => Ok(i64::from(bits[0])),
            (Some(bits), _) => Ok(i64::from(bits[0] as i32)),
            _ => err("expected a constant expression"),
        }
    }

    // ── Names ─────────────────────────────────────────────────────────

    pub fn lookup_name(&self, name: &str) -> Option<Val> {
        for scope in self.scopes.iter().rev() {
            if let Some(v) = scope.get(name) {
                return Some(v.val.clone());
            }
        }
        self.globals.get(name).map(|v| v.val.clone())
    }

    fn declare(&mut self, name: &str, val: Val) {
        match self.scopes.last_mut() {
            Some(scope) => scope.insert(name.to_owned(), Var { val }),
            None => self.globals.insert(name.to_owned(), Var { val }),
        };
    }
}
