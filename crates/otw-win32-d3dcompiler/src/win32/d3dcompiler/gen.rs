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

    // ── Aggregates ────────────────────────────────────────────────────

    /// The parts of an aggregate: matrix rows, array elements, struct
    /// fields.
    pub fn parts(&mut self, v: &Val) -> R<Vec<Val>> {
        match (&v.ty, &v.at) {
            (_, At::Parts(p)) => Ok(p.clone()),
            (Ty::Matrix(b, r, c), At::Columns(cols)) => {
                let mut rows = Vec::new();
                for i in 0..*r {
                    let mut comps = Vec::new();
                    for col in cols.iter().take(*c as usize) {
                        comps.push(self.component(col, i)?);
                    }
                    rows.push(if *c == 1 { comps[0].clone() } else { Val { ty: Ty::Vector(*b, *c), at: At::Gather(comps) } });
                }
                Ok(rows)
            }
            (Ty::Matrix(b, r, c), At::Imm(bits)) => {
                // A matrix of one repeated constant.
                Ok((0..*r).map(|_| Val::imm(Ty::vec(*b, *c), *bits)).collect())
            }
            (Ty::Array(_, n), At::Lazy(_)) => (0..*n).map(|i| self.element(v, &Val::uint(i))).collect(),
            (Ty::Array(e, n), At::Imm(bits)) => Ok((0..*n).map(|_| Val::imm((**e).clone(), *bits)).collect()),
            (Ty::Struct(s), At::Imm(bits)) => Ok(s.fields.iter().map(|f| Val::imm(f.ty.clone(), *bits)).collect()),
            (Ty::Struct(st), At::Buf(b)) => {
                let mut out = Vec::new();
                let mut at = 0;
                for f in &st.fields {
                    out.push(self.buf_offset(&f.ty, b, at)?);
                    at += packed_size(&f.ty);
                }
                Ok(out)
            }
            (Ty::Array(e, n), At::Buf(_)) => {
                let _ = e;
                (0..*n).map(|i| self.element(v, &Val::uint(i))).collect()
            }
            (Ty::Matrix(bb, r, c), At::Buf(b)) => {
                // Row by row, as the structure's components are counted.
                let row = Ty::vec(*bb, *c);
                (0..*r).map(|i| self.buf_offset(&row, b, u32::from(i) * packed_size(&row))).collect()
            }
            (_, At::Select(index, choices)) => {
                let mut per: Vec<Vec<Val>> = Vec::new();
                for c in choices.clone() {
                    per.push(self.parts(&c)?);
                }
                let count = per.first().map_or(0, Vec::len);
                Ok((0..count)
                    .map(|k| {
                        let options: Vec<Val> = per.iter().map(|p| p[k].clone()).collect();
                        Val { ty: options[0].ty.clone(), at: At::Select(index.clone(), options) }
                    })
                    .collect())
            }
            _ => err(format!("{} has no parts", v.ty.name())),
        }
    }

    /// Element `index` of an array, row of a matrix or component of a
    /// vector.
    pub fn element(&mut self, v: &Val, index: &Val) -> R<Val> {
        let constant = index.as_imm().map(|b| b[0]);
        match (&v.ty, &v.at) {
            (Ty::Array(e, n), At::Lazy(mem)) => {
                let stride = if mem.packed { cb_size(e, mem.row_major).next_multiple_of(16) } else { 16 * e.regs() };
                if let Some(i) = constant {
                    if i >= *n {
                        return err(format!("array index {i} out of bounds"));
                    }
                    return Ok(self.from_mem(e, Mem { byte: mem.byte + i * stride, ..*mem }));
                }
                if mem.file == file::TEMP {
                    let parts = self.parts(v)?;
                    let index = self.to_index(index)?;
                    return Ok(Val { ty: (**e).clone(), at: At::Select(Box::new(index), parts) });
                }
                // Relative addressing: the register is index * stride
                // (+ the relative index already there).
                let index = self.to_index(index)?;
                let regs = stride / 16;
                let mut offset = if regs == 1 { index } else { self.op2(op::IMUL, UINT, false, &[&index, &Val::uint(regs)])? };
                if let Some(rel) = mem.rel {
                    let previous = Val::reg(UINT, rel.file, rel.index);
                    let previous = self.swizzle(&previous, &[rel.component])?;
                    offset = self.op(op::IADD, UINT, &[&offset, &previous])?;
                }
                let offset = self.materialize(&offset)?;
                let At::Reg(r) = &offset.at else { return err("relative index") };
                let at = if r.file == file::TEMP && r.rel.is_none() {
                    Relative { file: file::TEMP, index: [r.index[0], 0], component: r.swz[0] }
                } else {
                    let t = self.tmp(&UINT);
                    self.store(&t, &offset)?;
                    let At::Reg(tr) = &t.at else { return err("relative index") };
                    Relative { file: file::TEMP, index: [tr.index[0], 0], component: tr.swz[0] }
                };
                let element = self.from_mem(e, Mem { rel: Some(at), ..*mem });
                // `pending`: dims checked by the caller.
                let _ = n;
                Ok(element)
            }
            (Ty::Array(e, n), At::Object(first)) => match constant {
                Some(i) if i < *n => Ok(Val { ty: (**e).clone(), at: At::Object(first + i) }),
                Some(i) => err(format!("array index {i} out of bounds")),
                None => {
                    let index = self.to_index(index)?;
                    let _ = n;
                    Ok(Val { ty: Ty::Array(e.clone(), *n), at: At::ObjectSelect(Box::new(index), *first, *n) }.retyped_element())
                }
            },
            (Ty::Buf(uav, kind), At::Object(slot)) => {
                let f = if *uav { file::UNORDERED_ACCESS_VIEW } else { file::RESOURCE };
                match &**kind {
                    BufKind::Typed(info) => {
                        let coord = self.coerce(index, &Ty::vec(B::Uint, info.load_comps()))?;
                        let coord = self.materialize(&coord)?;
                        let ty = Ty::vec(info.ret, info.comps);
                        Ok(Val { ty, at: At::Buf(Box::new(BufRef { file: f, slot: *slot, addr: Addr::Typed(coord), whole: false })) })
                    }
                    BufKind::Structured(e, _) => {
                        let i = self.to_index(index)?;
                        let addr = Addr::Structured(i, Val::uint(0));
                        Ok(Val { ty: e.clone(), at: At::Buf(Box::new(BufRef { file: f, slot: *slot, addr, whole: false })) })
                    }
                    BufKind::Raw => err("a byte address buffer is read with Load"),
                }
            }
            (Ty::Texture(info), At::Object(slot)) => {
                // texture[coord]: its texel on the first level.
                let info = *info;
                let n = info.load_comps();
                let coord = self.coerce(index, &Ty::vec(B::Int, n))?;
                let coord = if info.has_mips() {
                    let mut comps = self.scalars(&coord)?;
                    comps.push(Val::int(0));
                    self.from_scalars(&Ty::vec(B::Int, n + 1), &comps)?
                } else {
                    coord
                };
                let t = self.tmp(&Ty::Vector(info.ret, 4));
                let d = self.dst(&t)?;
                let c = self.src(&coord)?;
                let resource = dxbc::reg(file::RESOURCE, 1, [*slot, 0, 0], 0xF);
                self.emit(if info.dim == 4 || info.dim == 9 { op::LD_MS } else { op::LD }, &[d, c, resource]);
                let comps: Vec<u8> = (0..info.comps).collect();
                let r = self.swizzle(&t, &comps)?;
                Ok(r.retyped(Ty::vec(info.ret, info.comps)))
            }
            (Ty::Array(e, n), At::Buf(b)) => {
                if let Some(i) = constant {
                    if i >= *n {
                        return err(format!("array index {i} out of bounds"));
                    }
                }
                let mut b = (**b).clone();
                if b.whole {
                    // Group-shared memory: the structure.
                    let i = self.to_index(index)?;
                    if let Addr::Structured(at, _) = &mut b.addr {
                        *at = i;
                    }
                    b.whole = false;
                } else {
                    let i = self.to_index(index)?;
                    let size = Val::uint(packed_size(e));
                    let skip = self.mul_uint(&i, &size)?;
                    match &mut b.addr {
                        Addr::Structured(_, byte) | Addr::Raw(byte) => *byte = self.add_uint(byte, &skip)?,
                        Addr::Typed(_) => return err("an array in a typed buffer"),
                    }
                }
                Ok(Val { ty: (**e).clone(), at: At::Buf(Box::new(b)) })
            }
            (Ty::Matrix(b, _, c), _) => {
                let rows = self.parts(v)?;
                match constant {
                    Some(i) => rows.get(i as usize).cloned().ok_or_else(|| "matrix row out of range".into()),
                    None => {
                        let index = self.to_index(index)?;
                        Ok(Val { ty: Ty::vec(*b, *c), at: At::Select(Box::new(index), rows) })
                    }
                }
            }
            (Ty::Vector(..), _) | (Ty::Scalar(_), _) => {
                let n = if let Ty::Vector(_, n) = v.ty { n } else { 1 };
                match constant {
                    Some(i) => self.component(v, (i as u8).min(n - 1)),
                    None => {
                        let index = self.to_index(index)?;
                        let mut comps = Vec::new();
                        for c in 0..n {
                            comps.push(self.component(v, c)?);
                        }
                        Ok(Val { ty: comps[0].ty.clone(), at: At::Select(Box::new(index), comps) })
                    }
                }
            }
            (Ty::Array(e, _), At::Parts(parts))
                if constant.is_none() && matches!(self.stage, Stage::Geometry | Stage::Hull | Stage::Domain) && vertex_array(parts) =>
            {
                // A primitive's vertices or a patch's control points by
                // an index known when the program runs: v[r0.x + 0][1].
                let index = self.to_index(index)?;
                let At::Reg(r) = &index.at else { return err("relative index") };
                let rel = if r.file == file::TEMP && r.rel.is_none() {
                    Relative { file: file::TEMP, index: [r.index[0], 0], component: r.swz[0] }
                } else {
                    let t = self.tmp(&UINT);
                    self.store(&t, &index)?;
                    let At::Reg(tr) = &t.at else { return err("relative index") };
                    Relative { file: file::TEMP, index: [tr.index[0], 0], component: tr.swz[0] }
                };
                Ok(with_vertex_index(&parts[0], rel).retyped((**e).clone()))
            }
            (_, At::Parts(parts)) | (_, At::Select(_, parts)) if matches!(v.ty, Ty::Array(..)) => {
                let Ty::Array(e, _) = &v.ty else { unreachable!() };
                let all = if let At::Parts(_) = v.at { parts.clone() } else { self.parts(v)? };
                match constant {
                    Some(i) => all.get(i as usize).cloned().ok_or_else(|| "array index out of bounds".into()),
                    None => {
                        let index = self.to_index(index)?;
                        Ok(Val { ty: (**e).clone(), at: At::Select(Box::new(index), all) })
                    }
                }
            }
            _ => err(format!("cannot index a {}", v.ty.name())),
        }
    }

    /// An index as a uint scalar.
    fn to_index(&mut self, index: &Val) -> R<Val> {
        if index.ty.comps() != 1 {
            return err("an index must be a scalar");
        }
        let v = self.convert(index, B::Uint)?;
        self.materialize(&v)
    }

    /// Write `value` into the place `to` (types already matching).
    pub fn store(&mut self, to: &Val, value: &Val) -> R<()> {
        if let At::Buf(b) = &to.at {
            if to.ty.is_vector_like() {
                let b = (**b).clone();
                return self.buf_store(&to.ty, &b, value);
            }
        }
        match &to.at {
            At::Reg(_) => {
                let value = self.materialize(value)?;
                let n = to.ty.comps().max(1);
                let value = self.widen(&value, n)?;
                let At::Reg(r) = &to.at else { unreachable!() };
                let d = self.dst(to)?;
                let mut s = self.src(&value)?;
                // The source's component i goes to the destination's
                // component swz[i].
                let read = s.swizzle;
                let mut swz = [read[0]; 4];
                for i in 0..n as usize {
                    swz[r.swz[i] as usize & 3] = read[i];
                }
                if s.file == file::IMMEDIATE32 {
                    let mut vals = [s.value[0]; 4];
                    for i in 0..n as usize {
                        vals[r.swz[i] as usize & 3] = s.value[i];
                    }
                    s.value = vals;
                } else {
                    s.swizzle = swz;
                }
                // Integer negation and magnitude: through an integer add
                // (mov's modifiers are float ones).
                if s.modifier != 0 && matches!(value.ty.base(), Some(B::Int | B::Uint | B::Bool)) {
                    let zero = Operand { value: [0; 4], ..s };
                    let zero = Operand { file: file::IMMEDIATE32, dims: 0, modifier: 0, relative: [None; 3], ..zero };
                    self.emit(op::IADD, &[d, zero, s]);
                    return Ok(());
                }
                self.emit(op::MOV, &[d, s]);
                Ok(())
            }
            At::Gather(parts) => {
                for (i, p) in parts.clone().iter().enumerate() {
                    let c = self.component(value, (i as u8).min(value.ty.comps().max(1) - 1))?;
                    self.store(p, &c)?;
                }
                Ok(())
            }
            At::Select(index, choices) => {
                let index = (**index).clone();
                for (k, choice) in choices.clone().iter().enumerate() {
                    let hit = self.op(op::IEQ, BOOL, &[&index, &Val::uint(k as u32)])?;
                    let s = self.src(&hit)?;
                    self.emit_full(op::IF, false, true, &[s]);
                    self.store(choice, value)?;
                    self.emit(op::ENDIF, &[]);
                }
                Ok(())
            }
            At::Parts(_) | At::Lazy(_) | At::Columns(_) | At::Buf(_) => {
                let to_parts = self.parts(to)?;
                let from_parts = self.parts(value)?;
                if to_parts.len() != from_parts.len() {
                    return err(format!("cannot assign a {} to a {}", value.ty.name(), to.ty.name()));
                }
                for (t, f) in to_parts.iter().zip(&from_parts) {
                    self.store(t, f)?;
                }
                Ok(())
            }
            _ => err("not an l-value"),
        }
    }

    /// A copy of a value in new temporaries (for values that must not
    /// change under later writes).
    pub fn copy(&mut self, v: &Val) -> R<Val> {
        if matches!(v.at, At::Imm(_) | At::Object(_) | At::ObjectSelect(..)) || v.ty.is_object() {
            return Ok(v.clone());
        }
        let t = self.tmp(&v.ty);
        self.store(&t, v)?;
        Ok(t)
    }

    // ── Conversions ───────────────────────────────────────────────────

    /// The components of a scalar or vector as `b`.
    pub fn convert(&mut self, v: &Val, b: B) -> R<Val> {
        let from = match v.ty.base() {
            Some(f) => f,
            None => return err(format!("cannot convert a {}", v.ty.name())),
        };
        if from == b || (matches!(from, B::Int | B::Uint) && matches!(b, B::Int | B::Uint)) {
            return Ok(v.retyped(v.ty.with_base(b)));
        }
        if !v.ty.is_vector_like() {
            // Matrices and arrays: part by part.
            let parts = self.parts(v)?;
            let mut out = Vec::new();
            for p in parts {
                out.push(self.convert(&p, b)?);
            }
            return Ok(Val { ty: v.ty.with_base(b), at: At::Parts(out) });
        }
        let ty = v.ty.with_base(b);
        if let Some(bits) = v.as_imm() {
            return Ok(Val::imm(ty, bits.map(|x| convert_bits(x, from, b))));
        }
        match (from, b) {
            (_, B::Bool) => {
                let zero = if from == B::Float { Val::float(0.0) } else { Val::uint(0) };
                let opcode = if from == B::Float { op::NE } else { op::INE };
                self.op(opcode, ty, &[v, &zero])
            }
            (B::Bool, B::Float) => {
                let r = self.op(op::AND, ty.clone(), &[v, &Val::uint(0x3F80_0000)])?;
                Ok(r.retyped(ty))
            }
            (B::Bool, _) => self.op(op::AND, ty, &[v, &Val::uint(1)]),
            (B::Float, B::Int) => self.op(op::FTOI, ty, &[v]),
            (B::Float, B::Uint) => self.op(op::FTOU, ty, &[v]),
            (B::Int, B::Float) => self.op(op::ITOF, ty, &[v]),
            (B::Uint, B::Float) => self.op(op::UTOF, ty, &[v]),
            _ => Ok(v.retyped(ty)),
        }
    }

    /// `v` made a value of `ty`: base conversion, a scalar spread, a
    /// vector cut (the implicit conversions and casts of HLSL).
    pub fn coerce(&mut self, v: &Val, ty: &Ty) -> R<Val> {
        if &v.ty == ty {
            return Ok(v.clone());
        }
        match (ty, &v.ty) {
            (Ty::Scalar(b) | Ty::Vector(b, _), Ty::Scalar(_) | Ty::Vector(..)) => {
                let n = ty.comps();
                let have = v.ty.comps();
                let shaped = if have == 1 {
                    self.widen(v, n)?
                } else if have >= n {
                    let comps: Vec<u8> = (0..n).collect();
                    self.swizzle(v, &comps)?
                } else {
                    return err(format!("cannot convert from '{}' to '{}'", v.ty.name(), ty.name()));
                };
                let shaped = if n == 1 { shaped.retyped(Ty::Scalar(shaped.ty.base().unwrap_or(*b))) } else { shaped };
                self.convert(&shaped, *b)
            }
            (Ty::Scalar(_) | Ty::Vector(..), Ty::Matrix(_, r, c)) => {
                // A matrix cut to its first row's components.
                let rows = self.parts(v)?;
                if *r == 1 || *c == 1 {
                    let mut comps = Vec::new();
                    for row in &rows {
                        for k in 0..row.ty.comps().max(1) {
                            comps.push(self.component(row, k)?);
                        }
                    }
                    let n = ty.comps() as usize;
                    comps.truncate(n);
                    let b = v.ty.base().unwrap_or(B::Float);
                    let g = if comps.len() == 1 { comps[0].clone() } else { Val { ty: Ty::vec(b, comps.len() as u8), at: At::Gather(comps) } };
                    return self.coerce(&g, ty);
                }
                let first = rows[0].clone();
                self.coerce(&first, ty)
            }
            (Ty::Matrix(b, r, c), Ty::Scalar(_)) => {
                let s = self.convert(v, *b)?;
                let row = self.widen(&s, *c)?;
                let row = if *c == 1 { s } else { row };
                Ok(Val { ty: ty.clone(), at: At::Parts(vec![row; *r as usize]) })
            }
            (Ty::Matrix(b, r, c), Ty::Matrix(_, vr, vc)) if vr >= r && vc >= c => {
                let rows = self.parts(v)?;
                let mut out = Vec::new();
                for row in rows.iter().take(*r as usize) {
                    let cut = Ty::vec(row.ty.base().unwrap_or(*b), *c);
                    let cut = self.coerce(row, &cut)?;
                    out.push(self.convert(&cut, *b)?);
                }
                Ok(Val { ty: ty.clone(), at: At::Parts(out) })
            }
            (Ty::Matrix(_, r, c), Ty::Vector(_, n)) if u32::from(*r) * u32::from(*c) == u32::from(*n) => {
                let comps: Vec<Val> = (0..*n).map(|k| self.component(v, k)).collect::<R<_>>()?;
                self.from_scalars(ty, &comps)
            }
            (Ty::Struct(_) | Ty::Array(..), Ty::Scalar(_)) => {
                // `(S)0`: every component that value.
                let count = ty.scalar_count();
                let comps: Vec<Val> = (0..count).map(|_| v.clone()).collect();
                self.from_scalars(ty, &comps)
            }
            (Ty::Array(e, n), Ty::Array(ve, vn)) if n == vn && e.scalar_count() == ve.scalar_count() => Ok(v.retyped(ty.clone())),
            (Ty::Struct(a), Ty::Struct(b)) if a.name == b.name => Ok(v.retyped(ty.clone())),
            _ => err(format!("cannot convert from '{}' to '{}'", v.ty.name(), ty.name())),
        }
    }

    /// Every scalar component of a value, in order.
    pub fn scalars(&mut self, v: &Val) -> R<Vec<Val>> {
        if v.ty.is_vector_like() {
            return (0..v.ty.comps()).map(|c| self.component(v, c)).collect();
        }
        let mut out = Vec::new();
        for p in self.parts(v)? {
            out.extend(self.scalars(&p)?);
        }
        Ok(out)
    }

    /// A value of `ty` from scalars in order (constructors, lists).
    pub fn from_scalars(&mut self, ty: &Ty, comps: &[Val]) -> R<Val> {
        let mut at = 0;
        let v = self.build(ty, comps, &mut at)?;
        if at != comps.len() {
            return err(format!("too many components for a {}", ty.name()));
        }
        Ok(v)
    }

    fn build(&mut self, ty: &Ty, comps: &[Val], at: &mut usize) -> R<Val> {
        match ty {
            Ty::Scalar(b) | Ty::Vector(b, _) => {
                let n = ty.comps().max(1) as usize;
                if *at + n > comps.len() {
                    return err(format!("not enough components for a {}", ty.name()));
                }
                let mut picked = Vec::new();
                for c in &comps[*at..*at + n] {
                    let c = self.convert(c, *b)?;
                    picked.push(c.retyped(Ty::Scalar(*b)));
                }
                *at += n;
                if n == 1 {
                    return Ok(picked.remove(0));
                }
                // All from one register in order: a swizzle of it.
                let g = Val { ty: ty.clone(), at: At::Gather(picked) };
                self.simplify_gather(g)
            }
            Ty::Matrix(b, r, c) => {
                let row = Ty::vec(*b, *c);
                let rows = (0..*r).map(|_| self.build(&row, comps, at)).collect::<R<Vec<Val>>>()?;
                Ok(Val { ty: ty.clone(), at: At::Parts(rows) })
            }
            Ty::Array(e, n) => {
                let parts = (0..*n).map(|_| self.build(e, comps, at)).collect::<R<Vec<Val>>>()?;
                Ok(Val { ty: ty.clone(), at: At::Parts(parts) })
            }
            Ty::Struct(s) => {
                let parts = s.fields.iter().map(|f| self.build(&f.ty, comps, at)).collect::<R<Vec<Val>>>()?;
                Ok(Val { ty: ty.clone(), at: At::Parts(parts) })
            }
            _ => err(format!("cannot construct a {}", ty.name())),
        }
    }

    /// A gather of immediates is an immediate; of components of one
    /// register, a swizzle of it.
    fn simplify_gather(&mut self, g: Val) -> R<Val> {
        let At::Gather(parts) = &g.at else { return Ok(g) };
        if let Some(bits) = parts.iter().map(|p| p.as_imm().map(|b| b[0])).collect::<Option<Vec<u32>>>() {
            let mut out = [0u32; 4];
            for (i, b) in bits.iter().enumerate().take(4) {
                out[i] = *b;
            }
            return Ok(Val::imm(g.ty.clone(), out));
        }
        if let At::Reg(first) = &parts[0].at {
            let same = parts.iter().all(|p| match &p.at {
                At::Reg(r) => r.file == first.file && r.index == first.index && r.rel == first.rel && r.modifier == first.modifier,
                _ => false,
            });
            if same {
                let mut r = first.clone();
                for (i, p) in parts.iter().enumerate() {
                    if let At::Reg(pr) = &p.at {
                        r.swz[i] = pr.swz[0];
                    }
                }
                for i in parts.len()..4 {
                    r.swz[i] = r.swz[parts.len() - 1];
                }
                return Ok(Val { ty: g.ty.clone(), at: At::Reg(r) });
            }
        }
        Ok(g)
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

    // ── Program ───────────────────────────────────────────────────────

    /// Translate a whole program for `entry`.
    pub fn program(&mut self, tree: &[External], entry: &str) -> R<()> {
        let mut globals_cb: Vec<(VarDecl, Ty)> = Vec::new();
        let mut used_cb: Vec<u32> = tree
            .iter()
            .filter_map(|e| match e {
                External::CBuffer(_, Some(slot), _) => Some(*slot),
                _ => None,
            })
            .collect();
        let explicit_t: Vec<u32> = Vec::new();
        let _ = explicit_t;
        let mut next_t = 0u32;
        let mut next_s = 0u32;
        let mut next_u = 0u32;
        for ext in tree {
            match ext {
                External::Struct(name, fields) => {
                    let mut defs = Vec::new();
                    for f in fields {
                        let base = self.resolve(&f.ty)?;
                        let ty = self.with_arrays(base, &f.arrays)?;
                        defs.push(FieldDef {
                            name: f.name.clone(),
                            ty,
                            semantic: f.semantic.clone(),
                            interpolation: interpolation(&f.modifiers),
                            row_major: f.ty.row_major.unwrap_or(false),
                        });
                    }
                    self.structs.insert(name.clone(), Rc::new(StructDef { name: name.clone(), fields: defs }));
                }
                External::Typedef(ty, name, arrays) => {
                    self.typedefs.insert(name.clone(), (ty.clone(), arrays.clone()));
                }
                External::Function(f) => self.functions.push(Rc::new(f.clone())),
                External::CBuffer(cb_name, slot, vars) => {
                    if let Some(s) = slot {
                        self.user_packed_cbuffers.push(*s);
                    }
                    let slot = match slot {
                        Some(s) => *s,
                        None => {
                            let mut s = 0;
                            while used_cb.contains(&s) {
                                s += 1;
                            }
                            used_cb.push(s);
                            s
                        }
                    };
                    let mut at = 0u32;
                    let mut variables = Vec::new();
                    for d in vars {
                        let base = self.resolve(&d.ty)?;
                        let ty = self.with_arrays(base, &d.arrays)?;
                        let row_major = d.ty.row_major.unwrap_or(false);
                        at = match d.binding.packoffset {
                            Some((reg, comp)) => reg * 16 + comp * 4,
                            None => cb_place(at, &ty, row_major),
                        };
                        let mem = Mem { file: file::CONSTANT_BUFFER, slot, byte: at, rel: None, packed: true, row_major };
                        let val = self.from_mem(&ty, mem);
                        self.globals.insert(d.name.clone(), Var { val });
                        let mut variable = rdef_variable(&d.name, &ty, at, row_major);
                        variable.default = self.default_value(d.init.as_ref(), &ty, row_major);
                        variables.push(variable);
                        at += cb_size(&ty, row_major);
                    }
                    self.cbuffers.push((slot, at.div_ceil(16), false));
                    self.rdef_cbuffers.push((slot, reflect::CBuffer { name: cb_name.clone(), kind: 0, size: at.next_multiple_of(16), flags: 0, variables }));
                }
                External::Var(decls) => {
                    for d in decls {
                        let base = self.resolve(&d.ty)?;
                        let ty = self.with_arrays(base, &d.arrays)?;
                        if ty.is_object() {
                            let count = match &ty {
                                Ty::Array(_, n) => *n,
                                _ => 1,
                            };
                            let element = match &ty {
                                Ty::Array(e, _) => (**e).clone(),
                                t => t.clone(),
                            };
                            let slot = match (&element, d.binding.register) {
                                (_, Some((_, n))) => n,
                                (Ty::Texture(_) | Ty::Buf(false, _), None) => next_t,
                                (Ty::Buf(true, _), None) => next_u,
                                _ => next_s,
                            };
                            match &element {
                                Ty::Buf(true, kind) => {
                                    for k in 0..count {
                                        self.uavs.push((slot + k, (**kind).clone()));
                                    }
                                    next_u = next_u.max(slot + count);
                                }
                                Ty::Buf(false, kind) => {
                                    for k in 0..count {
                                        match &**kind {
                                            BufKind::Typed(info) => self.textures.push((slot + k, *info)),
                                            BufKind::Structured(e, _) => self.buffers.push((slot + k, packed_size(e))),
                                            BufKind::Raw => self.buffers.push((slot + k, 0)),
                                        }
                                    }
                                    next_t = next_t.max(slot + count);
                                }
                                Ty::Texture(info) => {
                                    for k in 0..count {
                                        self.textures.push((slot + k, *info));
                                    }
                                    next_t = next_t.max(slot + count);
                                }
                                Ty::Sampler(cmp) => {
                                    for k in 0..count {
                                        self.samplers.push((slot + k, *cmp));
                                    }
                                    next_s = next_s.max(slot + count);
                                }
                                _ => {}
                            }
                            let (bindings, element_cb) = rdef_binding(&d.name, &element, slot, count);
                            // Bound where the program said: user packed.
                            let user_packed = u32::from(d.binding.register.is_some());
                            self.rdef_bindings.extend(bindings.map(|b| reflect::BoundResource { flags: b.flags | user_packed, ..b }));
                            if let Some(cb) = element_cb {
                                self.rdef_cbuffers.push((u32::MAX, cb));
                            }
                            self.globals.insert(d.name.clone(), Var { val: Val { ty, at: At::Object(slot) } });
                            continue;
                        }
                        if d.modifiers.groupshared {
                            // Group-shared memory: g#, structures of the
                            // element's size.
                            let g = self.shared.len() as u32;
                            let (element, count, whole) = match &ty {
                                Ty::Array(e, n) => ((**e).clone(), *n, true),
                                t => (t.clone(), 1, false),
                            };
                            let stride = packed_size(&element);
                            if stride == 0 {
                                return err(format!("groupshared {}", ty.name()));
                            }
                            if stride.saturating_mul(count) > 32768 {
                                return err("X3696: more than 32 KB of group-shared memory");
                            }
                            self.shared.push((stride, count));
                            let b = BufRef { file: file::THREAD_GROUP_SHARED_MEMORY, slot: g, addr: Addr::Structured(Val::uint(0), Val::uint(0)), whole };
                            self.globals.insert(d.name.clone(), Var { val: Val { ty, at: At::Buf(Box::new(b)) } });
                            continue;
                        }
                        if d.modifiers.is_static {
                            let val = self.tmp(&ty);
                            self.globals.insert(d.name.clone(), Var { val: val.clone() });
                            if d.modifiers.is_const {
                                // A constant: folded where it is used when it
                                // is one.
                                if let Some(init) = &d.init {
                                    if ty.is_vector_like() {
                                        if let Ok(v) = self.expr(init) {
                                            if let Ok(v) = self.coerce(&v, &ty) {
                                                if v.as_imm().is_some() {
                                                    self.globals.insert(d.name.clone(), Var { val: v });
                                                    continue;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            self.statics.push((val, d.init.clone()));
                            continue;
                        }
                        if matches!(ty, Ty::String) {
                            continue;
                        }
                        globals_cb.push((d.clone(), ty));
                    }
                }
            }
        }
        // Uniforms outside cbuffers: $Globals.
        if !globals_cb.is_empty() {
            let mut s = 0;
            while used_cb.contains(&s) {
                s += 1;
            }
            let mut at = 0u32;
            let mut end = 0u32;
            let mut variables = Vec::new();
            for (d, ty) in &globals_cb {
                let row_major = d.ty.row_major.unwrap_or(false);
                at = match d.binding.register {
                    Some(('c', n)) => n * 16,
                    _ => match d.binding.packoffset {
                        Some((reg, comp)) => reg * 16 + comp * 4,
                        None => cb_place(at.max(end), ty, row_major),
                    },
                };
                let mem = Mem { file: file::CONSTANT_BUFFER, slot: s, byte: at, rel: None, packed: true, row_major };
                let val = self.from_mem(ty, mem);
                self.globals.insert(d.name.clone(), Var { val });
                let mut variable = rdef_variable(&d.name, ty, at, row_major);
                variable.default = self.default_value(d.init.as_ref(), ty, row_major);
                variables.push(variable);
                at += cb_size(ty, row_major);
                end = end.max(at);
            }
            self.cbuffers.push((s, end.div_ceil(16), false));
            variables.sort_by_key(|v| v.offset);
            self.rdef_cbuffers.push((s, reflect::CBuffer { name: "$Globals".into(), kind: 0, size: end.next_multiple_of(16), flags: 0, variables }));
        }
        let main = self
            .functions
            .iter()
            .find(|f| f.name == entry && f.body.is_some())
            .cloned()
            .ok_or_else(|| format!("error X3501: '{entry}': entrypoint not found"))?;
        self.entry(&main)
    }

    fn entry(&mut self, main: &Rc<Function>) -> R<()> {
        let attribute = |name: &str| main.attributes.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
        match self.stage {
            Stage::Compute => {
                let n = attribute("numthreads").ok_or("error X3676: a compute shader needs [numthreads(x, y, z)]")?;
                if n.len() != 3 || n.iter().any(|&k| !(1..=1024).contains(&k)) || n[2] > 64 || n.iter().product::<i64>() > 1024 {
                    return err("X3653: [numthreads] out of range");
                }
                self.thread_group = Some([n[0] as u32, n[1] as u32, n[2] as u32]);
            }
            Stage::Geometry => {
                let n = attribute("maxvertexcount").ok_or("error X3514: a geometry shader needs [maxvertexcount(n)]")?;
                match n.first() {
                    Some(&k) if (1..=1024).contains(&k) => self.gs_max_vertices = k as u32,
                    _ => return err("[maxvertexcount] out of range"),
                }
                if let Some(i) = attribute("instance") {
                    match i.first() {
                        Some(&k) if (1..=32).contains(&k) && self.major >= 5 => self.gs_instances = k as u32,
                        _ => return err("[instance] out of range"),
                    }
                }
            }
            Stage::Hull | Stage::Domain => self.tess_attributes(main)?,
            Stage::Pixel => self.early_depth = attribute("earlydepthstencil").is_some(),
            _ => {}
        }
        self.scopes.push(HashMap::new());
        // Registers taken before the body: the statics'.
        let first_temp = self.next_temp;
        self.entry_body(main)?;
        if self.stage == Stage::Hull {
            // The patch constant function: the fork phase, after the
            // control point phase (main), writing the patch constants
            // to outputs of its own.
            let name = main
                .attribute_words
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case("patchconstantfunc"))
                .map(|(_, w)| w.clone())
                .ok_or("error X3526: a hull shader needs [patchconstantfunc(\"name\")]")?;
            let constants = self
                .functions
                .iter()
                .find(|f| f.name == name && f.body.is_some())
                .cloned()
                .ok_or_else(|| format!("error X3526: patch constant function '{name}' not found"))?;
            let special = core::mem::take(&mut self.special_inputs);
            self.tess.control_point_phase = Some((self.program.instructions.len(), special, self.max_temp));
            // The fork phase's temporaries start again after the statics'.
            self.next_temp = first_temp;
            self.max_temp = first_temp;
            self.control_outputs = core::mem::take(&mut self.outputs);
            self.tess.fork = true;
            self.entry_body(&constants)?;
            self.tess.fork = false;
        }
        self.scopes.pop();
        Ok(())
    }

    /// A hull or domain shader's attributes: the domain (both), the
    /// partitioning, output topology, output control points and largest
    /// factor (hull shaders).
    fn tess_attributes(&mut self, main: &Rc<Function>) -> R<()> {
        let word = |name: &str| main.attribute_words.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, w)| w.to_ascii_lowercase());
        let number = |name: &str| main.attributes.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).and_then(|(_, v)| v.first().copied());
        self.tess.domain = match word("domain").as_deref() {
            Some("isoline") => 1,
            Some("tri") => 2,
            Some("quad") => 3,
            Some(other) => return err(format!("X3000: unknown domain '{other}'")),
            None => return err("X3526: a hull or domain shader needs [domain(\"tri\" | \"quad\" | \"isoline\")]"),
        };
        if self.stage == Stage::Domain {
            return Ok(());
        }
        self.tess.partitioning = match word("partitioning").as_deref() {
            Some("integer") => 1,
            Some("pow2") => 2,
            Some("fractional_odd") => 3,
            Some("fractional_even") => 4,
            Some(other) => return err(format!("X3000: unknown partitioning '{other}'")),
            None => return err("X3526: a hull shader needs [partitioning(...)]"),
        };
        self.tess.output_primitive = match word("outputtopology").as_deref() {
            Some("point") => 1,
            Some("line") => 2,
            Some("triangle_cw") => 3,
            Some("triangle_ccw") => 4,
            Some(other) => return err(format!("X3000: unknown output topology '{other}'")),
            None => return err("X3526: a hull shader needs [outputtopology(...)]"),
        };
        self.tess.output_points = match number("outputcontrolpoints") {
            Some(n) if (0..=32).contains(&n) => n as u32,
            Some(_) => return err("X3000: [outputcontrolpoints] out of range (0 to 32)"),
            None => return err("X3526: a hull shader needs [outputcontrolpoints(n)]"),
        };
        let factor = number("maxtessfactor").map(|n| n as f32).or_else(|| word("maxtessfactor").and_then(|w| w.parse::<f32>().ok()));
        if let Some(f) = factor {
            if !(1.0..=64.0).contains(&f) {
                return err("X3000: [maxtessfactor] out of range (1 to 64)");
            }
            self.tess.max_factor = Some(f);
        }
        Ok(())
    }

    /// An entry function's body: its parameters bound to the stage's
    /// inputs (copied into temporaries the program may change), the
    /// statics set, the body, its result and out parameters written to
    /// the outputs, and `ret`.
    fn entry_body(&mut self, main: &Rc<Function>) -> R<()> {
        let mut args = Vec::new();
        let mut outs: Vec<(Val, Option<String>, Ty, u32)> = Vec::new();
        for p in &main.params {
            let base = self.resolve(&p.ty)?;
            let ty = self.with_arrays(base, &p.arrays)?;
            if let Ty::Stream(vertex, kind) = &ty {
                if self.stage != Stage::Geometry {
                    return err("a stream outside a geometry shader");
                }
                let index = self.streams.len() as u32;
                if index > 0 && (self.major < 5 || *kind != 1 || self.streams.iter().any(|s| s.topology != 1)) {
                    return err("X4580: several streams must all be point streams (gs_5_0)");
                }
                let place = self.stream_output(vertex, None, index, 0)?;
                let topology = match kind {
                    1 => 1,
                    2 => 3,
                    _ => 5,
                };
                self.streams.push(OutStream { place, topology });
                args.push(Val { ty: ty.clone(), at: At::Object(index) });
                continue;
            }
            if p.ty.name == "InputPatch" || p.ty.name == "OutputPatch" {
                let Ty::Array(point, n) = &ty else { return err("a patch") };
                let output = p.ty.name == "OutputPatch";
                let source = match (self.stage, output, self.tess.fork) {
                    (Stage::Hull, false, false) => Source::Inputs(file::INPUT),
                    (Stage::Hull, false, true) | (Stage::Domain, true, _) => Source::Inputs(file::INPUT_CONTROL_POINT),
                    (Stage::Hull, true, true) => Source::ControlOutputs,
                    _ => return err(format!("X3000: an {} here", p.ty.name)),
                };
                if source == Source::ControlOutputs {
                    if *n != self.tess.output_points {
                        return err(format!("X3000: OutputPatch of {n} points, [outputcontrolpoints({})]", self.tess.output_points));
                    }
                    self.tess.reads_output_patch = true;
                } else {
                    if self.tess.input_points != 0 && self.tess.input_points != *n {
                        return err(format!("X3000: patches of {} and {n} control points", self.tess.input_points));
                    }
                    self.tess.input_points = *n;
                }
                self.source = source;
                let first = self.input_value(point, p.binding.semantic.as_deref(), 0);
                self.source = Source::Inputs(file::INPUT);
                let first = first?;
                let parts = (0..*n).map(|k| with_vertex(&first, k)).collect();
                args.push(Val { ty: ty.clone(), at: At::Parts(parts) });
                continue;
            }
            if self.stage == Stage::Domain && !p.modifiers.is_out {
                // What is not the domain location or the primitive ID is
                // the patch constants (vpc#).
                let semantic = p.binding.semantic.as_deref().map(|s| split_semantic(s).0.to_ascii_uppercase());
                if !matches!(semantic.as_deref(), Some("SV_DOMAINLOCATION" | "SV_PRIMITIVEID")) {
                    self.source = Source::Patch;
                    let value = self.input_value(&ty, p.binding.semantic.as_deref(), 0);
                    self.source = Source::Inputs(file::INPUT);
                    args.push(value?);
                    continue;
                }
            }
            if self.stage == Stage::Geometry {
                if let Some(primitive) = &p.modifiers.primitive {
                    let (code, vertices) = match primitive.as_str() {
                        "point" => (1, 1),
                        "line" => (2, 2),
                        "triangle" => (3, 3),
                        "lineadj" => (6, 4),
                        _ => (7, 6),
                    };
                    let Ty::Array(vertex, n) = &ty else { return err("a geometry shader's primitive must be an array of vertices") };
                    if *n != vertices {
                        return err(format!("X4510: a {primitive} has {vertices} vertices, not {n}"));
                    }
                    if self.gs_input.is_some() {
                        return err("a geometry shader takes one primitive");
                    }
                    self.gs_input = Some((code, vertices));
                    let first = self.input_value(vertex, p.binding.semantic.as_deref(), interpolation(&p.modifiers))?;
                    let parts = (0..vertices).map(|k| with_vertex(&first, k)).collect();
                    args.push(Val { ty: ty.clone(), at: At::Parts(parts) });
                    continue;
                }
            }
            if p.modifiers.is_out && !p.modifiers.is_in {
                let v = self.tmp(&ty);
                outs.push((v.clone(), p.binding.semantic.clone(), ty, interpolation(&p.modifiers)));
                args.push(v);
                continue;
            }
            if p.modifiers.uniform {
                return err("uniform entry point parameters are not supported");
            }
            let value = self.input_value(&ty, p.binding.semantic.as_deref(), interpolation(&p.modifiers))?;
            let v = self.copy(&value)?;
            if p.modifiers.is_out {
                outs.push((v.clone(), p.binding.semantic.clone(), ty, interpolation(&p.modifiers)));
            }
            args.push(v);
        }
        // Static globals.
        for (val, init) in self.statics.clone() {
            match init {
                Some(e) => {
                    let v = self.expr_for(&e, &val.ty)?;
                    let v = self.coerce(&v, &val.ty)?;
                    self.store(&val, &v)?;
                }
                None => {
                    let zero = self.coerce(&Val::uint(0), &val.ty.with_base(B::Uint))?;
                    let zero = zero.retyped(val.ty.clone());
                    self.store(&val, &zero)?;
                }
            }
        }
        let ret_ty = self.resolve(&main.ret)?;
        let result = self.inline(main, args)?;
        // Outputs.
        if ret_ty != Ty::Void {
            self.output_value(&ret_ty, main.semantic.as_deref(), &result, 0)?;
        }
        for (v, semantic, ty, interp) in outs {
            self.output_value(&ty, semantic.as_deref(), &v, interp)?;
        }
        self.emit(op::RET, &[]);
        Ok(())
    }

    /// The input value of an entry parameter (a struct's fields by their
    /// semantics).
    fn input_value(&mut self, ty: &Ty, semantic: Option<&str>, interp: u32) -> R<Val> {
        if let Ty::Struct(s) = ty {
            let mut parts = Vec::new();
            for (i, f) in s.fields.iter().enumerate() {
                self.align = i == 0;
                parts.push(self.input_value(&f.ty, f.semantic.as_deref(), f.interpolation.max(interp))?);
            }
            return Ok(Val { ty: ty.clone(), at: At::Parts(parts) });
        }
        let semantic = semantic.ok_or_else(|| "error X4502: an input without a semantic".to_string())?;
        let (name, index) = split_semantic(semantic);
        let upper = name.to_ascii_uppercase();
        // System values in registers of their own.
        let special = match (self.stage, upper.as_str()) {
            (Stage::Compute, "SV_DISPATCHTHREADID") => Some((file::INPUT_THREAD_ID, 3)),
            (Stage::Compute, "SV_GROUPID") => Some((file::INPUT_THREAD_GROUP_ID, 3)),
            (Stage::Compute, "SV_GROUPTHREADID") => Some((file::INPUT_THREAD_ID_IN_GROUP, 3)),
            (Stage::Compute, "SV_GROUPINDEX") => Some((file::INPUT_THREAD_ID_IN_GROUP_FLATTENED, 1)),
            (Stage::Geometry | Stage::Hull | Stage::Domain, "SV_PRIMITIVEID") => Some((file::INPUT_PRIMITIVEID, 1)),
            (Stage::Hull, "SV_OUTPUTCONTROLPOINTID") if !self.tess.fork => Some((file::OUTPUT_CONTROL_POINT_ID, 1)),
            (Stage::Geometry, "SV_GSINSTANCEID") => Some((file::INPUT_GS_INSTANCE_ID, 1)),
            (Stage::Compute, _) => return err(format!("X4502: invalid compute shader input semantic '{semantic}'")),
            _ => None,
        };
        if self.stage == Stage::Domain && upper == "SV_DOMAINLOCATION" {
            let most = if self.tess.domain == 2 { 3 } else { 2 };
            if !ty.is_vector_like() || ty.comps() > most || ty.base() != Some(B::Float) {
                return err(format!("'SV_DomainLocation' must be a float{most} in this domain"));
            }
            let m = mask(ty.comps());
            match self.special_inputs.iter_mut().find(|(g, _)| *g == file::INPUT_DOMAIN_POINT) {
                Some((_, have)) => *have |= m,
                None => self.special_inputs.push((file::INPUT_DOMAIN_POINT, m)),
            }
            return Ok(Val::reg(ty.clone(), file::INPUT_DOMAIN_POINT, [0, 0]));
        }
        if let Some((f, most)) = special {
            if !ty.is_vector_like() || ty.comps() > most || !matches!(ty.base(), Some(B::Uint | B::Int)) {
                return err(format!("'{semantic}' must be a uint{}", if most > 1 { format!(" vector of at most {most}") } else { String::new() }));
            }
            let m = if matches!(f, file::INPUT_THREAD_ID_IN_GROUP_FLATTENED | file::INPUT_PRIMITIVEID | file::INPUT_GS_INSTANCE_ID | file::OUTPUT_CONTROL_POINT_ID) {
                1
            } else {
                mask(ty.comps())
            };
            match self.special_inputs.iter_mut().find(|(g, _)| *g == f) {
                Some((_, have)) => *have |= m,
                None => self.special_inputs.push((f, m)),
            }
            return Ok(Val::reg(ty.clone(), f, [0, 0]));
        }
        if !ty.is_vector_like() {
            if let Ty::Matrix(b, r, c) = ty {
                let mut rows = Vec::new();
                for i in 0..*r {
                    let row = Ty::vec(*b, *c);
                    self.align = *r > 1;
                    rows.push(self.input_value(&row, Some(&format!("{name}{}", index + u32::from(i))), interp)?);
                }
                return Ok(Val { ty: ty.clone(), at: At::Parts(rows) });
            }
            if let Ty::Array(e, n) = ty {
                // An array: its elements by consecutive semantic indices
                // (SV_TessFactor[4]).
                let mut elements = Vec::new();
                for i in 0..*n {
                    self.align = true;
                    elements.push(self.input_value(e, Some(&format!("{name}{}", index + i)), interp)?);
                }
                return Ok(Val { ty: ty.clone(), at: At::Parts(elements) });
            }
            return err(format!("an input of type {}", ty.name()));
        }
        let b = ty.base().unwrap_or(B::Float);
        let comps = ty.comps();
        let system_value = match upper.as_str() {
            "SV_POSITION" if self.stage == Stage::Pixel => 1,
            "SV_VERTEXID" => 6,
            "SV_INSTANCEID" => 8,
            "SV_ISFRONTFACE" => 9,
            "SV_PRIMITIVEID" => 7,
            "SV_SAMPLEINDEX" => 10,
            _ => 0,
        };
        match self.source {
            Source::Inputs(_) if matches!(self.stage, Stage::Hull | Stage::Domain) => {
                // A patch's control points: one signature for every
                // phase that reads them.
                let f = if let Source::Inputs(f) = self.source { f } else { file::INPUT };
                let register = match self.inputs.iter_mut().find(|io| io.semantic.eq_ignore_ascii_case(&name) && io.index == index) {
                    Some(io) => {
                        io.comps = io.comps.max(comps);
                        io.mask = mask(io.comps);
                        io.register
                    }
                    None => {
                        let register = self.inputs.len() as u32;
                        self.inputs.push(Io { semantic: name, index, system_value: 0, base: b, comps, register, mask: mask(comps), interpolation: 0, stream: 0 });
                        register
                    }
                };
                return Ok(Val::reg(ty.clone(), f, [register, 0]));
            }
            Source::Patch => {
                let system_value = tess_factor_name(&upper, self.tess.domain, index)?.unwrap_or(0);
                if system_value != 0 && (comps != 1 || b != B::Float) {
                    return err(format!("'{name}' must be a float or an array of them"));
                }
                let align = core::mem::take(&mut self.align) || system_value == TRI_INSIDE;
                let (register, m) = match self.patch.iter().find(|io| io.semantic.eq_ignore_ascii_case(&name) && io.index == index) {
                    Some(io) => (io.register, io.mask),
                    None => {
                        let (register, m) = self.packer.place(comps, align);
                        self.patch.push(Io { semantic: name, index, system_value, base: b, comps, register, mask: m, interpolation: 0, stream: 0 });
                        (register, m)
                    }
                };
                return Ok(masked_reg(ty.clone(), file::INPUT_PATCH_CONSTANT, register, m));
            }
            Source::ControlOutputs => {
                let Some(io) = self.control_outputs.iter().find(|io| io.semantic.eq_ignore_ascii_case(&name) && io.index == index) else {
                    return err(format!("X3000: '{name}{index}' is not an output control point's"));
                };
                return Ok(Val::reg(ty.clone(), file::OUTPUT_CONTROL_POINT, [io.register, 0]));
            }
            Source::Inputs(_) => {}
        }
        let register = self.inputs.len() as u32;
        let interpolation = if self.stage != Stage::Pixel {
            0
        } else if system_value == 1 {
            4
        } else if b != B::Float || system_value != 0 {
            1
        } else if interp != 0 {
            interp
        } else {
            2
        };
        self.inputs.push(Io { semantic: name, index, system_value, base: b, comps, register, mask: mask(comps), interpolation, stream: 0 });
        Ok(Val::reg(ty.clone(), file::INPUT, [register, 0]))
    }

    /// A geometry shader's output vertex on stream `stream`: its outputs
    /// declared (registers from 0 on each stream), as a place to store
    /// into before each emit.
    fn stream_output(&mut self, ty: &Ty, semantic: Option<&str>, stream: u32, interp: u32) -> R<Val> {
        if let Ty::Struct(s) = ty {
            let mut parts = Vec::new();
            for f in &s.fields {
                parts.push(self.stream_output(&f.ty, f.semantic.as_deref(), stream, f.interpolation.max(interp))?);
            }
            return Ok(Val { ty: ty.clone(), at: At::Parts(parts) });
        }
        let semantic = semantic.ok_or_else(|| "error X4503: an output without a semantic".to_string())?;
        let (name, index) = split_semantic(semantic);
        if let Ty::Matrix(b, r, c) = ty {
            let mut rows = Vec::new();
            for i in 0..*r {
                rows.push(self.stream_output(&Ty::vec(*b, *c), Some(&format!("{name}{}", index + u32::from(i))), stream, interp)?);
            }
            return Ok(Val { ty: ty.clone(), at: At::Parts(rows) });
        }
        if !ty.is_vector_like() {
            return err(format!("an output of type {}", ty.name()));
        }
        let system_value = match name.to_ascii_uppercase().as_str() {
            "SV_POSITION" => 1,
            "SV_CLIPDISTANCE" => 2,
            "SV_CULLDISTANCE" => 3,
            "SV_RENDERTARGETARRAYINDEX" => 4,
            "SV_VIEWPORTARRAYINDEX" => 5,
            _ => 0,
        };
        let register = self.outputs.iter().filter(|o| o.stream == stream).count() as u32;
        let b = ty.base().unwrap_or(B::Float);
        self.outputs.push(Io { semantic: name, index, system_value, base: b, comps: ty.comps(), register, mask: mask(ty.comps()), interpolation: interp, stream });
        Ok(Val::reg(ty.clone(), file::OUTPUT, [register, 0]))
    }

    pub(super) fn stream_place(&self, index: u32) -> R<Val> {
        self.streams.get(index as usize).map(|s| s.place.clone()).ok_or_else(|| "error X3000: not a stream".to_string())
    }

    pub(super) fn stream_count(&self) -> usize {
        self.streams.len()
    }

    /// Write an entry's result (or out parameter) to its outputs.
    fn output_value(&mut self, ty: &Ty, semantic: Option<&str>, value: &Val, interp: u32) -> R<()> {
        if let Ty::Struct(s) = ty {
            let parts = self.parts(value)?;
            for (i, (f, p)) in s.fields.iter().zip(parts).enumerate() {
                self.align = i == 0;
                self.output_value(&f.ty, f.semantic.as_deref(), &p, f.interpolation.max(interp))?;
            }
            return Ok(());
        }
        let semantic = semantic.ok_or_else(|| "error X4503: an output without a semantic".to_string())?;
        let (name, index) = split_semantic(semantic);
        let upper = name.to_ascii_uppercase();
        if let Ty::Matrix(b, r, c) = ty {
            let rows = self.parts(value)?;
            for i in 0..*r {
                self.align = *r > 1;
                self.output_value(&Ty::vec(*b, *c), Some(&format!("{name}{}", index + u32::from(i))), &rows[i as usize], interp)?;
            }
            return Ok(());
        }
        if let Ty::Array(e, n) = ty {
            // Elements by consecutive semantic indices (SV_TessFactor[4]).
            let elements = self.parts(value)?;
            for i in 0..*n {
                self.align = true;
                self.output_value(e, Some(&format!("{name}{}", index + i)), &elements[i as usize], interp)?;
            }
            return Ok(());
        }
        if !ty.is_vector_like() {
            return err(format!("an output of type {}", ty.name()));
        }
        if self.stage == Stage::Hull && self.tess.fork {
            // A patch constant: a tessellation factor or the program's.
            let b = ty.base().unwrap_or(B::Float);
            let system_value = tess_factor_name(&upper, self.tess.domain, index)?.unwrap_or(0);
            if system_value != 0 && (ty.comps() != 1 || b != B::Float) {
                return err(format!("'{name}' must be a float or an array of them"));
            }
            let align = core::mem::take(&mut self.align) || system_value == TRI_INSIDE;
            let (register, m) = self.packer.place(ty.comps(), align);
            self.outputs.push(Io { semantic: name, index, system_value, base: b, comps: ty.comps(), register, mask: m, interpolation: 0, stream: 0 });
            let to = masked_reg(ty.clone(), file::OUTPUT, register, m);
            return self.store(&to, value);
        }
        let b = ty.base().unwrap_or(B::Float);
        if self.stage == Stage::Pixel && upper == "SV_DEPTH" {
            self.writes_depth = true;
            let to = Val::reg(FLOAT, file::OUTPUT_DEPTH, [0, 0]);
            let v = self.coerce(value, &FLOAT)?;
            return self.store(&to, &v);
        }
        let (system_value, register) = match upper.as_str() {
            "SV_POSITION" => (1, self.outputs.len() as u32),
            "SV_TARGET" | "COLOR" if self.stage == Stage::Pixel => (64, index),
            "SV_CLIPDISTANCE" => (2, self.outputs.len() as u32),
            "SV_CULLDISTANCE" => (3, self.outputs.len() as u32),
            _ => (0, self.outputs.len() as u32),
        };
        let name = if self.stage == Stage::Pixel && upper == "COLOR" { "SV_Target".to_string() } else { name };
        let register = if self.stage == Stage::Pixel && system_value == 64 { register } else { self.outputs.len() as u32 };
        self.outputs.push(Io { semantic: name, index, system_value, base: b, comps: ty.comps(), register, mask: mask(ty.comps()), interpolation: interp, stream: 0 });
        let to = Val::reg(ty.clone(), file::OUTPUT, [register, 0]);
        self.store(&to, value)
    }

    // ── Functions ─────────────────────────────────────────────────────

    /// Generate a function's body in place, with its parameters bound to
    /// `args` (places for out parameters); its value.
    pub fn inline(&mut self, f: &Rc<Function>, args: Vec<Val>) -> R<Val> {
        self.depth += 1;
        if self.depth > 64 {
            return err(format!("'{}' calls itself", f.name));
        }
        let ret_ty = self.resolve(&f.ret)?;
        let ret = if ret_ty == Ty::Void { None } else { Some(self.tmp(&ret_ty)) };
        let body = f.body.clone().unwrap_or_default();
        let early = has_early_return(&body);
        let returned = if early { Some(self.tmp(&BOOL)) } else { None };
        if let Some(flag) = &returned {
            self.store(flag, &Val::uint(0))?;
        }
        let mut scope = HashMap::new();
        for (p, a) in f.params.iter().zip(args) {
            scope.insert(p.name.clone(), Var { val: a });
        }
        let saved_scopes = core::mem::take(&mut self.scopes);
        // Globals stay visible; the caller's locals do not.
        self.scopes.push(scope);
        self.frames.push(Frame { ret: ret.clone(), returned: returned.clone(), flow_depth: self.flow.len() });
        if early {
            self.emit(op::LOOP, &[]);
            self.flow.push(Flow::Loop { step: None, cond_at_end: None });
        }
        let mark = self.next_temp;
        self.inlining.push(f.clone());
        let result = self.statements(&body);
        self.inlining.pop();
        self.next_temp = mark;
        if early {
            self.emit(op::BREAK, &[]);
            self.emit(op::ENDLOOP, &[]);
            self.flow.pop();
        }
        self.frames.pop();
        self.scopes = saved_scopes;
        self.depth -= 1;
        result?;
        Ok(ret.unwrap_or_else(Val::void))
    }

    /// Call a user function: the overload that fits the arguments best.
    pub fn call_user(&mut self, name: &str, args: &[Expr]) -> R<Option<Val>> {
        let candidates: Vec<Rc<Function>> =
            self.functions.iter().filter(|f| f.name == name && f.params.len() == args.len() && f.body.is_some()).cloned().collect();
        if candidates.is_empty() {
            return Ok(None);
        }
        let mut values = Vec::new();
        for a in args {
            values.push(self.expr(a)?);
        }
        let mut best: Option<(u32, Rc<Function>)> = None;
        for f in &candidates {
            let mut cost = 0;
            let mut ok = true;
            for (p, v) in f.params.iter().zip(&values) {
                let base = self.resolve(&p.ty)?;
                let ty = self.with_arrays(base, &p.arrays)?;
                match conversion_cost(&v.ty, &ty) {
                    Some(c) => cost += c,
                    None => ok = false,
                }
            }
            if ok && best.as_ref().is_none_or(|(c, _)| cost < *c) {
                best = Some((cost, f.clone()));
            }
        }
        let Some((_, f)) = best else {
            let types: Vec<String> = values.iter().map(|v| v.ty.name()).collect();
            return err(format!("'{name}': no matching overload for ({})", types.join(", ")));
        };
        let mut bound = Vec::new();
        let mut writebacks = Vec::new();
        for (p, v) in f.params.iter().zip(&values) {
            let base = self.resolve(&p.ty)?;
            let ty = self.with_arrays(base, &p.arrays)?;
            if p.modifiers.is_out {
                let t = self.tmp(&ty);
                if p.modifiers.is_in {
                    let c = self.coerce(v, &ty)?;
                    self.store(&t, &c)?;
                }
                writebacks.push((v.clone(), t.clone()));
                bound.push(t);
                continue;
            }
            let c = self.coerce(v, &ty)?;
            // Constants, objects and uniforms are bound as they are (a
            // sampler index stays a constant); the rest is copied, as
            // the function may change its parameter.
            let keep = matches!(c.at, At::Imm(_) | At::Object(_) | At::ObjectSelect(..))
                || (!assigns(&f.body.clone().unwrap_or_default(), &p.name) && is_readonly(&c));
            bound.push(if keep { c } else { self.copy(&c)? });
        }
        let result = self.inline(&f, bound)?;
        for (to, from) in writebacks {
            let c = self.coerce(&from, &to.ty)?;
            self.store(&to, &c)?;
        }
        Ok(Some(result))
    }

    // ── Statements ────────────────────────────────────────────────────

    fn block(&mut self, stmts: &[Stmt]) -> R<()> {
        self.scopes.push(HashMap::new());
        let mark = self.next_temp;
        let result = self.statements(stmts);
        self.next_temp = mark;
        self.scopes.pop();
        result
    }

    /// Statements in turn. The temporaries a statement's expressions take
    /// are free again after it (declarations keep theirs: variables live
    /// on); the most ever taken is what the program declares.
    fn statements(&mut self, stmts: &[Stmt]) -> R<()> {
        for s in stmts {
            let mark = self.next_temp;
            self.stmt(s)?;
            if !matches!(s, Stmt::Decl(_)) {
                self.next_temp = mark;
            }
        }
        Ok(())
    }

    pub fn stmt(&mut self, s: &Stmt) -> R<()> {
        match s {
            Stmt::Empty => Ok(()),
            Stmt::Expr(e) => {
                self.expr(e)?;
                Ok(())
            }
            Stmt::Decl(decls) => {
                for d in decls {
                    self.local(d)?;
                }
                Ok(())
            }
            Stmt::Block(b) => self.block(b),
            Stmt::If(cond, then, otherwise) => {
                let c = self.condition(cond)?;
                let c = self.src(&c)?;
                self.emit_full(op::IF, false, true, &[c]);
                self.scoped(then)?;
                if let Some(o) = otherwise {
                    self.emit(op::ELSE, &[]);
                    self.scoped(o)?;
                }
                self.emit(op::ENDIF, &[]);
                Ok(())
            }
            Stmt::For(init, cond, step, body) => {
                self.scopes.push(HashMap::new());
                if let Some(i) = init {
                    self.stmt(i)?;
                }
                self.emit(op::LOOP, &[]);
                self.flow.push(Flow::Loop { step: step.clone(), cond_at_end: None });
                if let Some(c) = cond {
                    let c = self.condition(c)?;
                    let c = self.src(&c)?;
                    self.emit_full(op::BREAKC, false, false, &[c]);
                }
                self.scoped(body)?;
                if let Some(st) = step {
                    self.expr(st)?;
                }
                self.flow.pop();
                self.emit(op::ENDLOOP, &[]);
                self.after_loop()?;
                self.scopes.pop();
                Ok(())
            }
            Stmt::While(cond, body) => {
                self.emit(op::LOOP, &[]);
                self.flow.push(Flow::Loop { step: None, cond_at_end: None });
                let c = self.condition(cond)?;
                let c = self.src(&c)?;
                self.emit_full(op::BREAKC, false, false, &[c]);
                self.scoped(body)?;
                self.flow.pop();
                self.emit(op::ENDLOOP, &[]);
                self.after_loop()
            }
            Stmt::DoWhile(body, cond) => {
                self.emit(op::LOOP, &[]);
                self.flow.push(Flow::Loop { step: None, cond_at_end: Some(cond.clone()) });
                self.scoped(body)?;
                let c = self.condition(cond)?;
                let c = self.src(&c)?;
                self.emit_full(op::BREAKC, false, false, &[c]);
                self.flow.pop();
                self.emit(op::ENDLOOP, &[]);
                self.after_loop()
            }
            Stmt::Switch(value, cases) => {
                let v = self.expr(value)?;
                if v.ty.comps() != 1 {
                    return err("switch needs a scalar");
                }
                let v = self.convert(&v, B::Int)?;
                let v = self.src(&v)?;
                self.emit(op::SWITCH, &[v]);
                self.flow.push(Flow::Switch);
                for (labels, body) in cases {
                    for l in labels {
                        match l {
                            Some(e) => {
                                let n = self.const_int(e)?;
                                let o = self.src(&Val::int(n as i32))?;
                                self.emit(op::CASE, &[o]);
                            }
                            None => {
                                self.emit(op::DEFAULT, &[]);
                            }
                        }
                    }
                    self.block(body)?;
                }
                self.flow.pop();
                self.emit(op::ENDSWITCH, &[]);
                self.after_loop()
            }
            Stmt::Break => {
                if self.flow.len() <= self.frames.last().map_or(0, |f| f.flow_depth + usize::from(f.returned.is_some())) {
                    return err("break outside a loop or switch");
                }
                self.emit(op::BREAK, &[]);
                Ok(())
            }
            Stmt::Continue => {
                let Some(Flow::Loop { step, cond_at_end }) =
                    self.flow.iter().rev().find(|f| matches!(f, Flow::Loop { .. })).cloned()
                else {
                    return err("continue outside a loop");
                };
                if let Some(st) = step {
                    self.expr(&st)?;
                }
                if let Some(c) = cond_at_end {
                    let c = self.condition(&c)?;
                    let c = self.src(&c)?;
                    self.emit_full(op::BREAKC, false, false, &[c]);
                }
                self.emit(op::CONTINUE, &[]);
                Ok(())
            }
            Stmt::Discard => {
                let o = self.src(&Val::uint(TRUE))?;
                self.emit_full(op::DISCARD, false, true, &[o]);
                Ok(())
            }
            Stmt::Return(value) => {
                let frame = self.frames.last().cloned().ok_or("return outside a function")?;
                if let (Some(e), Some(ret)) = (value, &frame.ret) {
                    let v = self.expr_for(e, &ret.ty)?;
                    let v = self.coerce(&v, &ret.ty)?;
                    self.store(ret, &v)?;
                } else if let Some(e) = value {
                    self.expr(e)?;
                }
                if let Some(flag) = &frame.returned {
                    self.store(flag, &Val::uint(TRUE))?;
                    self.emit(op::BREAK, &[]);
                }
                Ok(())
            }
        }
    }

    /// After a loop or switch inside a function with early returns: a
    /// return inside it leaves the enclosing flow too.
    fn after_loop(&mut self) -> R<()> {
        if let Some(frame) = self.frames.last().cloned() {
            if let Some(flag) = frame.returned {
                if self.flow.len() > frame.flow_depth {
                    let c = self.src(&flag)?;
                    self.emit_full(op::BREAKC, false, true, &[c]);
                }
            }
        }
        Ok(())
    }

    fn scoped(&mut self, s: &Stmt) -> R<()> {
        match s {
            Stmt::Block(b) => self.block(b),
            other => {
                self.scopes.push(HashMap::new());
                let r = self.stmt(other);
                self.scopes.pop();
                r
            }
        }
    }

    /// A condition: a bool scalar.
    fn condition(&mut self, e: &Expr) -> R<Val> {
        let v = self.expr(e)?;
        if v.ty.comps() != 1 {
            if v.ty.comps() > 1 {
                let x = self.component(&v, 0)?;
                return self.convert(&x, B::Bool);
            }
            return err("a condition must be a scalar");
        }
        self.convert(&v, B::Bool)
    }

    fn local(&mut self, d: &VarDecl) -> R<()> {
        let base = self.resolve(&d.ty)?;
        let mut ty = self.with_arrays(base, &d.arrays)?;
        // `float a[] = {...}`: its size from the list.
        if let (Ty::Array(e, 0), Some(Expr::List(items))) = (&ty, &d.init) {
            let per = e.scalar_count().max(1);
            let total: u32 = items.len() as u32;
            let n = if items.iter().all(|i| matches!(i, Expr::List(_))) { total } else { total / per.min(total.max(1)) };
            ty = Ty::Array(e.clone(), n.max(1));
        }
        if ty.is_object() {
            // A local texture or sampler: an alias.
            let v = match &d.init {
                Some(e) => self.expr(e)?,
                None => return err("a local object needs a value"),
            };
            self.declare(&d.name, v);
            return Ok(());
        }
        if d.modifiers.is_const && d.modifiers.is_static || d.modifiers.is_const {
            if let Some(e) = &d.init {
                if ty.is_vector_like() {
                    let v = self.expr_for(e, &ty)?;
                    let v = self.coerce(&v, &ty)?;
                    if v.as_imm().is_some() {
                        self.declare(&d.name, v);
                        return Ok(());
                    }
                    let place = self.tmp(&ty);
                    self.store(&place, &v)?;
                    self.declare(&d.name, place);
                    return Ok(());
                }
            }
        }
        let place = if matches!(ty, Ty::Struct(_)) && holds_array(&ty) && self.indexed_at_run_time(&d.name) {
            // A struct whose array is indexed by a value known when the
            // program runs: all of it in an indexable temporary, so the
            // index is a relative one (x0[r0.x + 4]), not a test of each
            // element.
            let x = self.indexable.len() as u32;
            self.indexable.push(ty.regs().max(1));
            self.from_mem(&ty, Mem { file: file::INDEXABLE_TEMP, slot: x, byte: 0, rel: None, packed: false, row_major: true })
        } else {
            self.tmp(&ty)
        };
        if let Some(e) = &d.init {
            let v = self.expr_for(e, &ty)?;
            let v = self.coerce(&v, &ty)?;
            self.store(&place, &v)?;
        } else if d.modifiers.is_static {
            let zero = self.coerce(&Val::uint(0), &ty.with_base(B::Uint))?;
            self.store(&place, &zero.retyped(ty.clone()))?;
        }
        self.declare(&d.name, place);
        Ok(())
    }

    /// An expression whose type is known from where it goes (an
    /// initializer list takes it).
    pub fn expr_for(&mut self, e: &Expr, ty: &Ty) -> R<Val> {
        if let Expr::List(items) = e {
            let mut comps = Vec::new();
            for item in items {
                let v = match (item, ty) {
                    (Expr::List(_), Ty::Array(inner, _)) => self.expr_for(item, inner)?,
                    (Expr::List(_), Ty::Struct(_)) => {
                        // Nested lists in structs: flattened.
                        self.flat_list(item)?
                    }
                    _ => self.expr(item)?,
                };
                comps.extend(self.scalars(&v)?);
            }
            if comps.len() == 1 && ty.scalar_count() > 1 {
                let c = comps[0].clone();
                comps = vec![c; ty.scalar_count() as usize];
            }
            return self.from_scalars(ty, &comps);
        }
        self.expr(e)
    }

    fn flat_list(&mut self, e: &Expr) -> R<Val> {
        let Expr::List(items) = e else { return self.expr(e) };
        let mut comps = Vec::new();
        for item in items {
            let v = self.flat_list(item)?;
            comps.extend(self.scalars(&v)?);
        }
        let n = comps.len() as u32;
        let b = comps.first().and_then(|c| c.ty.base()).unwrap_or(B::Float);
        let ty = Ty::Array(Box::new(Ty::Scalar(b)), n);
        self.from_scalars(&ty, &comps)
    }

    // ── Output ────────────────────────────────────────────────────────

    /// The bytecode of the program generated.
    pub fn finish(mut self) -> R<Vec<u8>> {
        self.program.temp_count = self.max_temp;
        // Whether constant buffers are indexed at run time.
        for o in &self.program.operands {
            if o.file == file::CONSTANT_BUFFER && o.relative[1].is_some() {
                for cb in self.cbuffers.iter_mut().filter(|c| c.0 == o.index[0]) {
                    cb.2 = true;
                }
            }
        }
        let mut w = Writer::default();
        match self.stage {
            Stage::Hull => {
                if self.tess.input_points == 0 {
                    return err("X3000: a hull shader needs an InputPatch<point type, count>");
                }
                w.phase(op::HS_DECLS);
                w.tess_declaration(op::DCL_INPUT_CONTROL_POINT_COUNT, self.tess.input_points);
                w.tess_declaration(op::DCL_OUTPUT_CONTROL_POINT_COUNT, self.tess.output_points);
                w.tess_declaration(op::DCL_TESS_DOMAIN, self.tess.domain);
                w.tess_declaration(op::DCL_TESS_PARTITIONING, self.tess.partitioning);
                w.tess_declaration(op::DCL_TESS_OUTPUT_PRIMITIVE, self.tess.output_primitive);
                if let Some(f) = self.tess.max_factor {
                    w.max_tess_factor(f);
                }
            }
            Stage::Domain => {
                if self.tess.input_points == 0 {
                    return err("X3000: a domain shader needs an OutputPatch<point type, count>");
                }
                w.tess_declaration(op::DCL_INPUT_CONTROL_POINT_COUNT, self.tess.input_points);
                w.tess_declaration(op::DCL_TESS_DOMAIN, self.tess.domain);
            }
            _ => {}
        }
        // refactoringAllowed, and forceEarlyDepthStencil.
        w.global_flags(1 | if self.early_depth { 4 } else { 0 });
        self.cbuffers.sort_by_key(|c| c.0);
        self.cbuffers.dedup_by_key(|c| c.0);
        for (slot, size, dynamic) in &self.cbuffers {
            w.constant_buffer(*slot, (*size).max(1), *dynamic);
        }
        self.samplers.sort_by_key(|s| s.0);
        self.samplers.dedup_by_key(|s| s.0);
        for (slot, cmp) in &self.samplers {
            w.sampler(*slot, *cmp);
        }
        let ret_of = |b: B| match b {
            B::Float => 5,
            B::Int => 3,
            B::Uint | B::Bool => 4,
        };
        self.textures.sort_by_key(|t| t.0);
        self.textures.dedup_by_key(|t| t.0);
        for (slot, info) in &self.textures {
            w.resource(*slot, info.dim, ret_of(info.ret));
        }
        self.buffers.sort_by_key(|t| t.0);
        self.buffers.dedup_by_key(|t| t.0);
        for (slot, stride) in &self.buffers {
            w.resource_buffer(*slot, *stride);
        }
        self.uavs.sort_by_key(|u| u.0);
        self.uavs.dedup_by_key(|u| u.0);
        for (slot, kind) in &self.uavs {
            match kind {
                BufKind::Typed(info) => w.uav_typed(*slot, info.dim, ret_of(info.ret)),
                BufKind::Structured(ty, counter) => w.uav_structured(*slot, packed_size(ty), *counter != Counter::None),
                BufKind::Raw => w.uav_raw(*slot),
            }
        }
        for (g, (stride, count)) in self.shared.iter().enumerate() {
            w.shared_structured(g as u32, *stride, *count);
        }
        if let Some(size) = self.thread_group {
            w.thread_group(size);
        }
        if self.stage == Stage::Hull {
            self.hull_phases(&mut w);
        } else {
            self.stage_declarations(&mut w)?;
        }
        let component = |b: B| match b {
            B::Float => 3,
            B::Int => 2,
            B::Uint | B::Bool => 1,
        };
        let element = |io: &Io, output: bool| Element {
            name: io.semantic.clone(),
            index: io.index,
            system_value: if io.system_value == 64 { 0 } else { io.system_value },
            component_type: component(io.base),
            register: io.register,
            mask: io.mask,
            rw_mask: if output { !io.mask & 0xF } else { io.mask },
        };
        let isgn: Vec<Element> = self.inputs.iter().map(|io| element(io, false)).collect();
        // A hull shader's outputs are its control points', its patch
        // constants (PCSG) the fork phase's; a domain shader reads them.
        let (control, patch): (&[Io], Option<Vec<Element>>) = match self.stage {
            Stage::Hull => (&self.control_outputs, Some(self.outputs.iter().map(|io| element(io, true)).collect())),
            Stage::Domain => (&self.outputs, Some(self.patch.iter().map(|io| element(io, false)).collect())),
            _ => (&self.outputs, None),
        };
        let mut osgn: Vec<Element> = control.iter().map(|io| element(io, true)).collect();
        if self.writes_depth {
            osgn.push(Element { name: "SV_Depth".into(), index: 0, system_value: 0, component_type: 3, register: u32::MAX, mask: 1, rw_mask: 0xE });
        }
        let kind = match self.stage {
            Stage::Pixel => 0,
            Stage::Vertex => 1,
            Stage::Geometry => 2,
            Stage::Hull => 3,
            Stage::Domain => 4,
            Stage::Compute => 5,
        };
        let minor = 0;
        let code = w.program(kind, self.major, minor);
        let tag = if self.major >= 5 { *b"SHEX" } else { *b"SHDR" };
        let outputs = if self.stage == Stage::Geometry && self.major >= 5 {
            let streams: Vec<u32> = self.outputs.iter().map(|o| o.stream).collect();
            (*b"OSG5", dxbc::signature5(&osgn, &streams))
        } else {
            (*b"OSGN", dxbc::signature(&osgn))
        };
        let rdef = self.rdef(kind, minor);
        let mut chunks = vec![(*b"RDEF", rdef), (*b"ISGN", dxbc::signature(&isgn)), outputs];
        if let Some(mut patch) = patch {
            // By register, then component, as fxc lists packed elements.
            patch.sort_by_key(|e| (e.register, e.mask.trailing_zeros()));
            chunks.push((*b"PCSG", dxbc::signature(&patch)));
        }
        let stats: Vec<u8> = reflect::stat::count(&code).iter().flat_map(|w| w.to_le_bytes()).collect();
        chunks.push((tag, code));
        let requires = self.requires();
        if requires != 0 {
            chunks.push((*b"SFI0", requires.to_le_bytes().to_vec()));
        }
        chunks.push((*b"STAT", stats));
        Ok(dxbc::container(&chunks))
    }

    /// What the program needs of the device (SFI0, D3D_SHADER_REQUIRES_*):
    /// early depth stencil (2), UAVs outside the pixel and compute stages
    /// (4), UAVs past the first eight (8).
    fn requires(&self) -> u64 {
        let mut flags = 0;
        if self.early_depth {
            flags |= 2;
        }
        if !self.uavs.is_empty() && !matches!(self.stage, Stage::Pixel | Stage::Compute) {
            flags |= 4;
        }
        if self.uavs.iter().any(|u| u.0 >= 8) {
            flags |= 8;
        }
        flags
    }

    /// A constant buffer variable's default value (its initializer, as
    /// RDEF holds it: the variable's bytes, each component where the
    /// buffer's packing puts it), or None without one or when it is not
    /// a constant. Nothing the evaluation emits is kept.
    fn default_value(&mut self, init: Option<&Expr>, ty: &Ty, row_major: bool) -> Option<Vec<u8>> {
        let init = init?;
        let (instructions, operands, next, max) = (self.program.instructions.len(), self.program.operands.len(), self.next_temp, self.max_temp);
        let indexable = self.indexable.len();
        let value = self.expr_for(init, ty).and_then(|v| self.coerce(&v, ty));
        let mut bytes = vec![0u8; cb_size(ty, row_major) as usize];
        let placed = value.ok().is_some_and(|v| self.place_default(&v, ty, row_major, 0, &mut bytes).is_some());
        self.program.instructions.truncate(instructions);
        self.program.operands.truncate(operands);
        self.indexable.truncate(indexable);
        (self.next_temp, self.max_temp) = (next, max);
        placed.then_some(bytes)
    }

    /// The components of the constant `v` (of `ty`) into `out` from byte
    /// `at`, by a constant buffer's packing.
    fn place_default(&mut self, v: &Val, ty: &Ty, row_major: bool, at: u32, out: &mut [u8]) -> Option<()> {
        let mut put = |byte: u32, bits: u32| -> Option<()> {
            out.get_mut(byte as usize..byte as usize + 4)?.copy_from_slice(&bits.to_le_bytes());
            Some(())
        };
        match ty {
            Ty::Scalar(_) | Ty::Vector(..) => {
                let bits = self.materialize(v).ok()?.as_imm()?;
                for c in 0..ty.comps().max(1) {
                    put(at + 4 * u32::from(c), bits[c as usize])?;
                }
                Some(())
            }
            Ty::Matrix(_, r, c) => {
                // As fxc (and vkd3d-shader after it) place a default:
                // value k of the initializer in reading order goes to
                // row k % rows, column k / rows, so a column-major matrix
                // takes its values register by register.
                let (r, c) = (u32::from(*r), u32::from(*c));
                let rows = self.parts(v).ok()?;
                for i in 0..r {
                    let bits = self.materialize(rows.get(i as usize)?).ok()?.as_imm()?;
                    for j in 0..c {
                        let k = i * c + j;
                        let (row, column) = (k % r, k / r);
                        let byte = if row_major { at + 16 * row + 4 * column } else { at + 16 * column + 4 * row };
                        put(byte, bits[j as usize])?;
                    }
                }
                Some(())
            }
            Ty::Array(e, n) => {
                let elements = self.parts(v).ok()?;
                let stride = cb_size(e, row_major).next_multiple_of(16);
                for k in 0..*n {
                    self.place_default(elements.get(k as usize)?, e, row_major, at + k * stride, out)?;
                }
                Some(())
            }
            Ty::Struct(s) => {
                let fields = self.parts(v).ok()?;
                let mut offset = at;
                for (f, value) in s.fields.iter().zip(&fields) {
                    let rm = row_major || f.row_major;
                    offset = cb_place(offset, &f.ty, rm);
                    self.place_default(value, &f.ty, rm, offset, out)?;
                    offset += cb_size(&f.ty, rm);
                }
                Some(())
            }
            _ => None,
        }
    }

    /// A hull shader's phases: the control point phase (main) with its
    /// inputs v[n][r], outputs and instructions, then the patch constant
    /// function split into fork and join phases as fxc splits it
    /// (`phases`), each with the control points it reads as vicp (and
    /// vocp), the patch constants it writes as outputs (the tessellation
    /// factors with their names) and, for a join phase, those it reads
    /// as vpc.
    fn hull_phases(&self, w: &mut Writer) {
        let (end, control_special, control_temps) =
            self.tess.control_point_phase.clone().unwrap_or((self.program.instructions.len(), Vec::new(), self.max_temp));
        let n = self.tess.input_points;
        w.phase(op::HS_CONTROL_POINT_PHASE);
        for (f, m) in &control_special {
            w.input_special(*f, *m);
        }
        for io in &self.inputs {
            w.input_points(file::INPUT, n, io.register, io.mask);
        }
        for io in &self.control_outputs {
            let sv = (1..=3).contains(&io.system_value).then_some(io.system_value);
            w.output(io.register, io.mask, sv);
        }
        w.temps(control_temps);
        // The indexable temporaries this phase uses.
        let used = |x: usize| self.program.instructions[..end].iter().any(|i| {
            self.program.operands[i.first as usize..(i.first + u32::from(i.count)) as usize]
                .iter()
                .any(|o| o.file == file::INDEXABLE_TEMP && o.index[0] == x as u32)
        });
        for (x, size) in self.indexable.iter().enumerate() {
            if used(x) {
                w.indexable_temp(x as u32, *size);
            }
        }
        self.instructions(w, 0, end);
        // The patch constant function, without its ret.
        let mut code: Vec<phases::Code> = self.program.instructions[end..]
            .iter()
            .map(|i| (*i, self.program.operands[i.first as usize..(i.first + u32::from(i.count)) as usize].to_vec()))
            .collect();
        if code.last().is_some_and(|(i, _)| i.opcode == op::RET) {
            code.pop();
        }
        let outputs: Vec<phases::Output> = self
            .outputs
            .iter()
            .map(|io| phases::Output { register: io.register, mask: io.mask, semantic: io.semantic.clone(), index: io.index })
            .collect();
        for phase in phases::split(&code, &outputs) {
            w.phase(if phase.join { op::HS_JOIN_PHASE } else { op::HS_FORK_PHASE });
            if phase.instances > 1 {
                w.phase_instances(phase.join, phase.instances);
            }
            let operands = || phase.code.iter().flat_map(|(_, ops)| ops.iter());
            let reads = |f: u8, register: u32, dim: usize| operands().any(|o| o.file == f && (o.index[dim] == register || o.relative[dim].is_some()));
            for (f, m) in &self.special_inputs {
                if operands().any(|o| o.file == *f) {
                    w.input_special(*f, *m);
                }
            }
            if operands().any(|o| o.file == file::INPUT_FORK_INSTANCE_ID) {
                w.input_special(file::INPUT_FORK_INSTANCE_ID, 1);
            }
            for io in &self.inputs {
                if reads(file::INPUT_CONTROL_POINT, io.register, 1) {
                    w.input_points(file::INPUT_CONTROL_POINT, n, io.register, io.mask);
                }
            }
            if self.tess.reads_output_patch {
                for io in &self.control_outputs {
                    if reads(file::OUTPUT_CONTROL_POINT, io.register, 1) {
                        w.input_points(file::OUTPUT_CONTROL_POINT, self.tess.output_points, io.register, io.mask);
                    }
                }
            }
            // A join phase reads what the fork phases wrote.
            let mut vpc: Vec<u32> = operands().filter(|o| o.file == file::INPUT_PATCH_CONSTANT).map(|o| o.index[0]).collect();
            vpc.sort_unstable();
            vpc.dedup();
            for r in vpc {
                // The components read.
                let m = operands()
                    .filter(|o| o.file == file::INPUT_PATCH_CONSTANT && o.index[0] == r)
                    .flat_map(|o| o.swizzle.iter())
                    .fold(0u8, |m, &c| m | (1 << (c & 3)));
                w.input_patch(r, m, None);
            }
            for &j in &phase.outputs {
                let io = &self.outputs[j];
                let sv = (io.system_value != 0).then(|| tess_factor_declared(io.system_value, io.index));
                w.output(io.register, io.mask, sv);
            }
            if let Some((first, count, m)) = phase.index_range {
                w.index_range(file::OUTPUT, first, m, count);
            }
            let mut temps = 0;
            for o in operands() {
                if o.file == file::TEMP {
                    temps = temps.max(o.index[0] + 1);
                }
                for r in o.relative.iter().flatten() {
                    if r.file == file::TEMP {
                        temps = temps.max(r.index[0] + 1);
                    }
                }
            }
            w.temps(temps);
            for (x, size) in self.indexable.iter().enumerate() {
                if operands().any(|o| o.file == file::INDEXABLE_TEMP && o.index[0] == x as u32) {
                    w.indexable_temp(x as u32, *size);
                }
            }
            for (inst, ops) in &phase.code {
                w.instruction(inst, ops);
            }
            w.instruction(
                &Instruction { opcode: op::RET, saturate: false, nonzero: false, return_type: 0, offset: [0; 3], first: 0, count: 0, target: 0 },
                &[],
            );
        }
    }

    fn temporaries(&self, w: &mut Writer, count: u32) {
        w.temps(count);
        for (x, size) in self.indexable.iter().enumerate() {
            w.indexable_temp(x as u32, *size);
        }
    }

    fn instructions(&self, w: &mut Writer, from: usize, to: usize) {
        for inst in &self.program.instructions[from..to] {
            let ops = &self.program.operands[inst.first as usize..(inst.first + u32::from(inst.count)) as usize];
            w.instruction(inst, ops);
        }
    }

    /// The other stages' input and output declarations, temporaries and
    /// instructions.
    fn stage_declarations(&self, w: &mut Writer) -> R<()> {
        for (f, m) in &self.special_inputs {
            w.input_special(*f, *m);
        }
        if let Some((primitive, _)) = self.gs_input {
            w.gs_input_primitive(primitive);
        }
        for io in &self.inputs {
            let m = io.mask;
            if let Some((_, vertices)) = self.gs_input {
                w.input_gs(vertices, io.register, m);
            } else if self.stage == Stage::Domain {
                w.input_points(file::INPUT_CONTROL_POINT, self.tess.input_points, io.register, m);
            } else if self.stage == Stage::Pixel {
                let sv = (io.system_value != 0).then_some(io.system_value);
                w.input_ps(io.register, m, io.interpolation, sv);
            } else {
                let sv = (io.system_value != 0).then_some(io.system_value);
                w.input(io.register, m, sv);
            }
        }
        for io in &self.patch {
            let sv = (io.system_value != 0).then(|| tess_factor_declared(io.system_value, io.index));
            w.input_patch(io.register, io.mask, sv);
        }
        if self.stage == Stage::Geometry {
            if self.streams.is_empty() {
                return err("X4577: a geometry shader needs an output stream");
            }
            if self.gs_input.is_none() {
                return err("X4576: a geometry shader needs a primitive input (point, line, triangle, ...)");
            }
            if self.gs_instances > 0 {
                w.gs_instances(self.gs_instances);
            }
            for (k, s) in self.streams.iter().enumerate() {
                if self.major >= 5 {
                    w.stream(k as u32);
                }
                if k == 0 || self.major >= 5 {
                    w.gs_output_topology(s.topology);
                }
                for io in self.outputs.iter().filter(|o| o.stream == k as u32) {
                    let sv = (1..=5).contains(&io.system_value).then_some(io.system_value);
                    w.output(io.register, io.mask, sv);
                }
            }
            w.gs_max_vertices(self.gs_max_vertices);
        } else {
            for io in &self.outputs {
                let sv = match io.system_value {
                    1..=3 => Some(io.system_value),
                    _ => None,
                };
                w.output(io.register, io.mask, sv);
            }
        }
        if self.writes_depth {
            w.output_depth();
        }
        self.temporaries(w, self.max_temp);
        self.instructions(w, 0, self.program.instructions.len());
        Ok(())
    }

    /// The RDEF chunk: the constant buffers (their variables marked used
    /// when the program reads one of their registers) and the bindings,
    /// samplers first, then shader resources, UAVs and constant buffers,
    /// as fxc orders them.
    fn rdef(&self, program_type: u32, minor: u32) -> Vec<u8> {
        let mut cbuffers = Vec::new();
        let mut bindings = self.rdef_bindings.clone();
        for (slot, cb) in &self.rdef_cbuffers {
            let mut cb = cb.clone();
            if *slot != u32::MAX {
                let reads: Vec<&Operand> =
                    self.program.operands.iter().filter(|o| o.file == file::CONSTANT_BUFFER && o.index[0] == *slot).collect();
                for v in &mut cb.variables {
                    let (first, last) = (v.offset / 16, (v.offset + v.size.max(1) - 1) / 16);
                    if reads.iter().any(|o| o.relative[1].is_some() || (first..=last).contains(&o.index[1])) {
                        v.flags |= 2;
                    }
                }
                let flags = u32::from(self.user_packed_cbuffers.contains(slot));
                bindings.push(reflect::BoundResource { name: cb.name.clone(), bind_point: *slot, bind_count: 1, flags, ..Default::default() });
            } else {
                // A structured buffer's element: used.
                for v in &mut cb.variables {
                    v.flags |= 2;
                }
            }
            cbuffers.push(cb);
        }
        let order = |t: u32| match t {
            3 => 0,
            0 | 1 => 3,
            2 | 5 | 7 => 1,
            _ => 2,
        };
        bindings.sort_by_key(|b| order(b.input_type));
        let r = reflect::Reflection { creator: CREATOR.into(), flags: self.flags, cbuffers, bindings, ..Default::default() };
        reflect::rdef(&r, self.major, minor, program_type)
    }
}

/// The compiler's name in RDEF (D3D11_SHADER_DESC::Creator).
pub(super) const CREATOR: &str = "OTW HLSL compiler";

/// D3D_SHADER_VARIABLE_TYPE of a component kind.
fn rdef_kind(b: B) -> u16 {
    match b {
        B::Bool => 1,
        B::Int => 2,
        B::Float => 3,
        B::Uint => 19,
    }
}

/// D3D_RESOURCE_RETURN_TYPE of a component kind.
fn rdef_return(b: B) -> u32 {
    match b {
        B::Float => 5,
        B::Int => 3,
        B::Uint | B::Bool => 4,
    }
}

/// A type as RDEF describes it (D3D11_SHADER_TYPE_DESC), its members
/// placed by a constant buffer's packing, or `tight` as in a structured
/// buffer (four bytes a component).
fn rdef_type(ty: &Ty, row_major: bool, tight: bool) -> reflect::VarType {
    use reflect::VarType;
    match ty {
        Ty::Scalar(b) => VarType { class: 0, kind: rdef_kind(*b), rows: 1, columns: 1, name: Some(ty.name()), ..VarType::default() },
        Ty::Vector(b, n) => VarType { class: 1, kind: rdef_kind(*b), rows: 1, columns: u16::from(*n), name: Some(ty.name()), ..VarType::default() },
        Ty::Matrix(b, r, c) => VarType {
            class: if row_major { 2 } else { 3 },
            kind: rdef_kind(*b),
            rows: u16::from(*r),
            columns: u16::from(*c),
            name: Some(ty.name()),
            ..VarType::default()
        },
        Ty::Array(e, n) => {
            let mut t = rdef_type(e, row_major, tight);
            t.elements = if t.elements == 0 { *n as u16 } else { t.elements.saturating_mul(*n as u16) };
            t
        }
        Ty::Struct(s) => {
            let mut at = 0;
            let mut members = Vec::new();
            for f in &s.fields {
                let rm = row_major || f.row_major;
                if tight {
                    members.push((f.name.clone(), at, rdef_type(&f.ty, rm, true)));
                    at += packed_size(&f.ty);
                } else {
                    at = cb_place(at, &f.ty, rm);
                    members.push((f.name.clone(), at, rdef_type(&f.ty, rm, false)));
                    at += cb_size(&f.ty, rm);
                }
            }
            VarType { class: 5, kind: 0, rows: 1, columns: ty.scalar_count() as u16, members, name: Some(s.name.clone()), ..VarType::default() }
        }
        _ => VarType { class: 4, name: Some(ty.name()), ..VarType::default() },
    }
}

fn rdef_variable(name: &str, ty: &Ty, offset: u32, row_major: bool) -> reflect::Variable {
    reflect::Variable { name: name.to_owned(), offset, size: cb_size(ty, row_major), ty: rdef_type(ty, row_major, false), ..Default::default() }
}

/// D3D_SRV_DIMENSION of a D3D10_SB_RESOURCE_DIMENSION.
fn rdef_dimension(dim: u32) -> u32 {
    match dim {
        1 => 1,
        2 => 2,
        3 => 4,
        4 => 6,
        5 => 8,
        6 => 9,
        7 => 3,
        8 => 5,
        9 => 7,
        10 => 10,
        _ => 0,
    }
}

/// The binding of a resource object `count` wide at `slot`, and for a
/// structured buffer the description of its element (a buffer of
/// D3D_CT_RESOURCE_BIND_INFO named after it, one variable `$Element`).
fn rdef_binding(name: &str, ty: &Ty, slot: u32, count: u32) -> (Option<reflect::BoundResource>, Option<reflect::CBuffer>) {
    let base = reflect::BoundResource { name: name.to_owned(), bind_point: slot, bind_count: count, ..Default::default() };
    let typed = |input_type: u32, info: &TexInfo| reflect::BoundResource {
        input_type,
        return_type: rdef_return(info.ret),
        dimension: rdef_dimension(info.dim),
        samples: if matches!(info.dim, 4 | 9) { 0 } else { u32::MAX },
        flags: (u32::from(info.comps.clamp(1, 4)) - 1) << 2,
        ..base.clone()
    };
    let element = |e: &Ty| reflect::CBuffer {
        name: name.to_owned(),
        kind: 3,
        size: packed_size(e),
        flags: 0,
        variables: vec![reflect::Variable { name: "$Element".into(), size: packed_size(e), ty: rdef_type(e, false, true), ..Default::default() }],
    };
    match ty {
        Ty::Texture(info) => (Some(typed(2, info)), None),
        Ty::Sampler(cmp) => (Some(reflect::BoundResource { input_type: 3, flags: if *cmp { 2 } else { 0 }, ..base.clone() }), None),
        Ty::Buf(uav, kind) => match &**kind {
            BufKind::Typed(info) => (Some(typed(if *uav { 4 } else { 2 }, info)), None),
            BufKind::Structured(e, counter) => {
                let input_type = match (uav, counter) {
                    (false, _) => 5,
                    (true, Counter::None) => 6,
                    (true, Counter::Append) => 9,
                    (true, Counter::Consume) => 10,
                };
                let b = reflect::BoundResource { input_type, return_type: 6, dimension: 1, samples: packed_size(e), ..base.clone() };
                (Some(b), Some(element(e)))
            }
            BufKind::Raw => (Some(reflect::BoundResource { input_type: if *uav { 8 } else { 7 }, return_type: 6, dimension: 11, samples: 0, ..base.clone() }), None),
        },
        _ => (None, None),
    }
}

impl Val {
    /// An object array indexed at run time, typed as its element.
    fn retyped_element(self) -> Val {
        match &self.ty {
            Ty::Array(e, _) => Val { ty: (**e).clone(), at: self.at },
            _ => self,
        }
    }
}

/// A geometry shader's input value (registers v[0][r]) as vertex
/// `vertex`'s (v[vertex][r]).
fn with_vertex(v: &Val, vertex: u32) -> Val {
    let at = match &v.at {
        At::Reg(r) if is_vertex_file(r.file) => {
            let mut r = r.clone();
            r.index[1] = vertex;
            At::Reg(r)
        }
        At::Parts(p) => At::Parts(p.iter().map(|x| with_vertex(x, vertex)).collect()),
        At::Columns(p) => At::Columns(p.iter().map(|x| with_vertex(x, vertex)).collect()),
        At::Gather(p) => At::Gather(p.iter().map(|x| with_vertex(x, vertex)).collect()),
        other => other.clone(),
    };
    Val { ty: v.ty.clone(), at }
}

/// Register files indexed by vertex or control point first.
fn is_vertex_file(f: u8) -> bool {
    matches!(f, file::INPUT | file::INPUT_CONTROL_POINT | file::OUTPUT_CONTROL_POINT)
}

/// A vertex's value (vertex 0's registers) as the vertex a register
/// holds the index of.
fn with_vertex_index(v: &Val, rel: Relative) -> Val {
    let at = match &v.at {
        At::Reg(r) if is_vertex_file(r.file) => {
            let mut r = r.clone();
            r.index[1] = 0;
            r.vrel = Some(rel);
            At::Reg(r)
        }
        At::Parts(p) => At::Parts(p.iter().map(|x| with_vertex_index(x, rel)).collect()),
        At::Columns(p) => At::Columns(p.iter().map(|x| with_vertex_index(x, rel)).collect()),
        At::Gather(p) => At::Gather(p.iter().map(|x| with_vertex_index(x, rel)).collect()),
        other => other.clone(),
    };
    Val { ty: v.ty.clone(), at }
}

/// Whether array parts are one value per vertex (`with_vertex` of the
/// first), registers of a vertex-indexed file.
fn vertex_array(parts: &[Val]) -> bool {
    fn has_vertex_register(v: &Val) -> bool {
        match &v.at {
            At::Reg(r) => is_vertex_file(r.file) && r.vrel.is_none(),
            At::Parts(p) | At::Columns(p) | At::Gather(p) => p.iter().any(has_vertex_register),
            _ => false,
        }
    }
    !parts.is_empty() && has_vertex_register(&parts[0]) && parts.iter().enumerate().all(|(k, p)| *p == with_vertex(&parts[0], k as u32))
}

/// A tessellation factor's system value in a signature (D3D_NAME): quad
/// edges 11 and insides 12, triangle edges 13 and inside 14, an
/// isoline's detail 15 and density 16 (its factors are density, then
/// detail); with how many of them the domain has.
fn tess_factor_name(semantic: &str, domain: u32, index: u32) -> R<Option<u32>> {
    let (name, count) = match (semantic, domain) {
        ("SV_TESSFACTOR", 3) => (11, 4),
        ("SV_INSIDETESSFACTOR", 3) => (12, 2),
        ("SV_TESSFACTOR", 2) => (13, 3),
        ("SV_INSIDETESSFACTOR", 2) => (14, 1),
        ("SV_TESSFACTOR", 1) => (if index == 0 { 16 } else { 15 }, 2),
        ("SV_TESSFACTOR" | "SV_INSIDETESSFACTOR", _) => return err(format!("X4516: {semantic} does not belong to this domain")),
        _ => return Ok(None),
    };
    if index >= count {
        return err(format!("X4516: {semantic}{index}: the domain has {count}"));
    }
    Ok(Some(name))
}

/// A triangle's inside factor (D3D_NAME_FINAL_TRI_INSIDE_TESSFACTOR):
/// placed as if it were an array of one, at .x of a register of its own.
const TRI_INSIDE: u32 = 14;

/// A tessellation factor's name in a declaration (D3D10_SB_NAME).
pub(super) fn tess_factor_declared(name: u32, index: u32) -> u32 {
    match name {
        11 => 11 + index.min(3),
        12 => 15 + index.min(1),
        13 => 17 + index.min(2),
        14 => 20,
        15 => 21,
        _ => 22,
    }
}

/// A value's bits as another component kind (constants).
pub(super) fn convert_bits(x: u32, from: B, to: B) -> u32 {
    match (from, to) {
        (_, B::Bool) => {
            let zero = if from == B::Float { f32::from_bits(x) == 0.0 } else { x == 0 };
            if zero {
                0
            } else {
                TRUE
            }
        }
        (B::Bool, B::Float) => {
            if x != 0 {
                1f32.to_bits()
            } else {
                0
            }
        }
        (B::Bool, _) => u32::from(x != 0),
        (B::Float, B::Int) => {
            let f = f32::from_bits(x);
            if f.is_nan() {
                0
            } else {
                (f as i32) as u32
            }
        }
        (B::Float, B::Uint) => {
            let f = f32::from_bits(x);
            if f.is_nan() {
                0
            } else {
                f as u32
            }
        }
        (B::Int, B::Float) => (x as i32 as f32).to_bits(),
        (B::Uint, B::Float) => (x as f32).to_bits(),
        _ => x,
    }
}

/// How far a value of `from` is from a parameter of `to` (None: no
/// implicit conversion).
fn conversion_cost(from: &Ty, to: &Ty) -> Option<u32> {
    if from == to {
        return Some(0);
    }
    match (from, to) {
        (Ty::Scalar(a) | Ty::Vector(a, _), Ty::Scalar(b) | Ty::Vector(b, _)) => {
            let (n, m) = (from.comps(), to.comps());
            let base = u32::from(a != b);
            if n == m {
                Some(base)
            } else if n == 1 {
                Some(2 + base)
            } else if n > m {
                Some(4 + base)
            } else {
                None
            }
        }
        (Ty::Matrix(a, r, c), Ty::Matrix(b, r2, c2)) if r == r2 && c == c2 => Some(u32::from(a != b)),
        (Ty::Array(a, n), Ty::Array(b, m)) if n == m => conversion_cost(a, b),
        (Ty::Texture(_), Ty::Texture(_)) | (Ty::Sampler(_), Ty::Sampler(_)) => Some(0),
        (Ty::Struct(a), Ty::Struct(b)) if a.name == b.name => Some(0),
        (Ty::Scalar(_), Ty::Matrix(..)) => Some(6),
        _ => None,
    }
}

/// D3D10_SB_INTERPOLATION_MODE asked for by modifiers (0: default).
fn interpolation(m: &Modifiers) -> u32 {
    let has = |w: &str| m.interpolation.iter().any(|x| x == w);
    if has("nointerpolation") {
        1
    } else if has("noperspective") {
        if has("sample") {
            7
        } else if has("centroid") {
            5
        } else {
            4
        }
    } else if has("sample") {
        6
    } else if has("centroid") {
        3
    } else if has("linear") {
        2
    } else {
        0
    }
}

/// Whether a value cannot change while a function runs (so a parameter
/// can be it).
fn is_readonly(v: &Val) -> bool {
    match &v.at {
        At::Reg(r) => matches!(r.file, file::CONSTANT_BUFFER | file::INPUT | file::IMMEDIATE32),
        At::Imm(_) | At::Object(_) => true,
        At::Parts(p) | At::Columns(p) | At::Gather(p) => p.iter().all(is_readonly),
        At::Lazy(m) => m.file == file::CONSTANT_BUFFER,
        _ => false,
    }
}

/// Whether statements return before their end (a return that is not the
/// last statement at the top).
fn has_early_return(body: &[Stmt]) -> bool {
    fn any_return(s: &Stmt) -> bool {
        match s {
            Stmt::Return(_) => true,
            Stmt::Block(b) => b.iter().any(any_return),
            Stmt::If(_, a, b) => any_return(a) || b.as_deref().is_some_and(any_return),
            Stmt::For(_, _, _, b) | Stmt::While(_, b) | Stmt::DoWhile(b, _) => any_return(b),
            Stmt::Switch(_, cases) => cases.iter().any(|(_, b)| b.iter().any(any_return)),
            _ => false,
        }
    }
    let n = body.len();
    body.iter().enumerate().any(|(i, s)| if i + 1 == n && matches!(s, Stmt::Return(_)) { false } else { any_return(s) })
}

/// Whether a type holds an array (a struct's field, at any depth).
fn holds_array(ty: &Ty) -> bool {
    match ty {
        Ty::Array(..) => true,
        Ty::Struct(s) => s.fields.iter().any(|f| holds_array(&f.ty)),
        _ => false,
    }
}

/// Whether an expression, or one inside it, is `f`'s.
fn any_expr(e: &Expr, f: &dyn Fn(&Expr) -> bool) -> bool {
    if f(e) {
        return true;
    }
    match e {
        Expr::Unary(_, x) | Expr::Post(_, x) | Expr::Cast(_, x) | Expr::Field(x, _) => any_expr(x, f),
        Expr::Binary(_, a, b) | Expr::Assign(_, a, b) | Expr::Index(a, b) | Expr::Comma(a, b) => any_expr(a, f) || any_expr(b, f),
        Expr::Ternary(a, b, c) => any_expr(a, f) || any_expr(b, f) || any_expr(c, f),
        Expr::Call(_, args) | Expr::Construct(_, args) | Expr::List(args) => args.iter().any(|a| any_expr(a, f)),
        Expr::Method(o, _, args) => any_expr(o, f) || args.iter().any(|a| any_expr(a, f)),
        _ => false,
    }
}

/// Whether a statement holds an expression that is `f`'s.
fn any_in_stmt(s: &Stmt, f: &dyn Fn(&Expr) -> bool) -> bool {
    let e = |x: &Expr| any_expr(x, f);
    match s {
        Stmt::Expr(x) => e(x),
        Stmt::Decl(d) => d.iter().any(|v| v.init.as_ref().is_some_and(e)),
        Stmt::Block(b) => b.iter().any(|s| any_in_stmt(s, f)),
        Stmt::If(c, a, b) => e(c) || any_in_stmt(a, f) || b.as_deref().is_some_and(|b| any_in_stmt(b, f)),
        Stmt::For(i, c, st, b) => {
            i.as_deref().is_some_and(|i| any_in_stmt(i, f)) || c.as_ref().is_some_and(e) || st.as_ref().is_some_and(e) || any_in_stmt(b, f)
        }
        Stmt::While(c, b) | Stmt::DoWhile(b, c) => e(c) || any_in_stmt(b, f),
        Stmt::Switch(v, cases) => e(v) || cases.iter().any(|(_, b)| b.iter().any(|s| any_in_stmt(s, f))),
        Stmt::Return(Some(x)) => e(x),
        _ => false,
    }
}

impl Gen {
    /// Whether the function being generated indexes an array inside the
    /// local `name` (`name.field[i]`) by something other than a number.
    fn indexed_at_run_time(&self, name: &str) -> bool {
        fn root(e: &Expr) -> Option<&str> {
            match e {
                Expr::Name(n) => Some(n),
                Expr::Field(b, _) | Expr::Index(b, _) => root(b),
                _ => None,
            }
        }
        let Some(f) = self.inlining.last() else { return false };
        let hit = |e: &Expr| match e {
            Expr::Index(base, index) => !matches!(**base, Expr::Name(_)) && root(base) == Some(name) && !matches!(**index, Expr::Int(..)),
            _ => false,
        };
        f.body.as_deref().unwrap_or_default().iter().any(|s| any_in_stmt(s, &hit))
    }
}

/// Whether statements assign to (or pass as out) the name.
fn assigns(body: &[Stmt], name: &str) -> bool {
    fn root(e: &Expr) -> Option<&str> {
        match e {
            Expr::Name(n) => Some(n),
            Expr::Field(b, _) | Expr::Index(b, _) => root(b),
            _ => None,
        }
    }
    fn in_expr(e: &Expr, name: &str) -> bool {
        match e {
            Expr::Assign(_, l, r) => root(l) == Some(name) || in_expr(l, name) || in_expr(r, name),
            Expr::Unary(op, x) if *op == "++" || *op == "--" => root(x) == Some(name) || in_expr(x, name),
            Expr::Post(_, x) => root(x) == Some(name) || in_expr(x, name),
            Expr::Unary(_, x) | Expr::Cast(_, x) | Expr::Field(x, _) => in_expr(x, name),
            Expr::Binary(_, a, b) | Expr::Index(a, b) | Expr::Comma(a, b) => in_expr(a, name) || in_expr(b, name),
            Expr::Ternary(a, b, c) => in_expr(a, name) || in_expr(b, name) || in_expr(c, name),
            // A call may take it as out: counted as a write.
            Expr::Call(_, args) | Expr::Construct(_, args) | Expr::List(args) => {
                args.iter().any(|a| root(a) == Some(name) || in_expr(a, name))
            }
            Expr::Method(o, _, args) => in_expr(o, name) || args.iter().any(|a| root(a) == Some(name) || in_expr(a, name)),
            _ => false,
        }
    }
    fn in_stmt(s: &Stmt, name: &str) -> bool {
        match s {
            Stmt::Expr(e) => in_expr(e, name),
            Stmt::Decl(d) => d.iter().any(|v| v.init.as_ref().is_some_and(|e| in_expr(e, name))),
            Stmt::Block(b) => b.iter().any(|s| in_stmt(s, name)),
            Stmt::If(c, a, b) => in_expr(c, name) || in_stmt(a, name) || b.as_deref().is_some_and(|b| in_stmt(b, name)),
            Stmt::For(i, c, st, b) => {
                i.as_deref().is_some_and(|i| in_stmt(i, name))
                    || c.as_ref().is_some_and(|c| in_expr(c, name))
                    || st.as_ref().is_some_and(|s| in_expr(s, name))
                    || in_stmt(b, name)
            }
            Stmt::While(c, b) | Stmt::DoWhile(b, c) => in_expr(c, name) || in_stmt(b, name),
            Stmt::Switch(v, cases) => in_expr(v, name) || cases.iter().any(|(_, b)| b.iter().any(|s| in_stmt(s, name))),
            Stmt::Return(Some(e)) => in_expr(e, name),
            _ => false,
        }
    }
    body.iter().any(|s| in_stmt(s, name))
}
