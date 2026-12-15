//! Shader reflection (`D3DReflect`): what a DXBC container says about
//! its program. The RDEF chunk holds the constant buffers with their
//! variables and types and the resources bound (textures, samplers,
//! UAVs, constant buffers by slot); ISGN/OSGN/OSG5/PCSG the signatures;
//! the program's declarations the thread group and the geometry and
//! tessellation settings; STAT the instruction counts.
//!
//! RDEF's layout (as fxc and vkd3d-shader write it, Wine reads it):
//!
//! - header: constant buffer count and offset, binding count and offset,
//!   target (program type word << 16 | major << 8 | minor; the type word
//!   is 0xFFFF pixel, 0xFFFE vertex, "GS", "HS", "DS", "CS"), compile
//!   flags, creator string offset; from model 5 "RD11" and six sizes
//!   (header 60, buffer 24, binding 32, variable 40, type 36, member 12)
//!   and a zero;
//! - a binding: name, D3D_SHADER_INPUT_TYPE, D3D_RESOURCE_RETURN_TYPE,
//!   D3D_SRV_DIMENSION, samples, bind point, bind count, flags;
//! - a constant buffer: name, variable count and offset, size, flags,
//!   D3D_CBUFFER_TYPE;
//! - a variable: name, offset, size, flags, type offset, default value
//!   offset; from model 5 first texture and count, first sampler and
//!   count;
//! - a type: class and kind, rows and columns, elements and member count
//!   (16 bits each), member offset; from model 5 four more words and a
//!   name offset. The four words (#418, read from fxc's output on
//!   Windows with D3DReflect's answers beside them, testdata/fxc): an
//!   interface pointer's interface type (GetSubType), a class's base
//!   class type (GetBaseClass), the number of interfaces a class
//!   implements and where the list of their type offsets is
//!   (GetNumInterfaces, GetInterfaceByIndex);
//! - a member: name, type offset, offset in the struct.
//!
//! Offsets are from the start of the chunk.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use otw_shader::dxbc::{container, Shader, SignatureElement, Stage};

/// A variable's or member's type (D3D11_SHADER_TYPE_DESC).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VarType {
    /// D3D_SHADER_VARIABLE_CLASS: 0 scalar, 1 vector, 2 matrix by rows,
    /// 3 matrix by columns, 4 object, 5 struct.
    pub class: u16,
    /// D3D_SHADER_VARIABLE_TYPE: 0 void, 1 bool, 2 int, 3 float, 19
    /// uint, ...
    pub kind: u16,
    pub rows: u16,
    pub columns: u16,
    /// Array elements (0: not an array).
    pub elements: u16,
    /// A struct's members: name, offset in bytes, type.
    pub members: Vec<(String, u32, VarType)>,
    /// The type's name (`float4x4`, a struct's name); model 5 only.
    pub name: Option<String>,
    /// An interface pointer's interface (D3D_SVC_INTERFACE_POINTER's
    /// GetSubType); model 5 only.
    pub subtype: Option<Box<VarType>>,
    /// A class's base class (GetBaseClass; its fields are the member
    /// `$super`); model 5 only.
    pub base: Option<Box<VarType>>,
    /// The interfaces a class implements itself (not its base class's);
    /// model 5 only.
    pub interfaces: Vec<VarType>,
}

/// A constant buffer's variable (D3D11_SHADER_VARIABLE_DESC).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    /// Offset in the buffer and size, in bytes.
    pub offset: u32,
    pub size: u32,
    /// D3D_SHADER_VARIABLE_FLAGS: 2 used.
    pub flags: u32,
    pub ty: VarType,
    pub default: Option<Vec<u8>>,
    /// First texture and count, first sampler and count (model 5;
    /// u32::MAX and 0 when none).
    pub texture: (u32, u32),
    pub sampler: (u32, u32),
}

impl Default for Variable {
    fn default() -> Self {
        Variable {
            name: String::new(),
            offset: 0,
            size: 0,
            flags: 0,
            ty: VarType::default(),
            default: None,
            texture: (u32::MAX, 0),
            sampler: (u32::MAX, 0),
        }
    }
}

/// A constant buffer (D3D11_SHADER_BUFFER_DESC).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CBuffer {
    pub name: String,
    /// D3D_CBUFFER_TYPE: 0 cbuffer, 1 tbuffer, 2 interface pointers, 3
    /// a structured buffer's element (one variable, `$Element`).
    pub kind: u32,
    /// Bytes.
    pub size: u32,
    pub flags: u32,
    pub variables: Vec<Variable>,
}

/// A resource bound (D3D11_SHADER_INPUT_BIND_DESC).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BoundResource {
    pub name: String,
    /// D3D_SHADER_INPUT_TYPE: 0 cbuffer, 1 tbuffer, 2 texture, 3
    /// sampler, 4 RW typed UAV, 5 structured, 6 RW structured, 7 byte
    /// address, 8 RW byte address, 9 append, 10 consume, 11 RW
    /// structured with counter.
    pub input_type: u32,
    /// D3D_RESOURCE_RETURN_TYPE: 1 unorm, 2 snorm, 3 sint, 4 uint, 5
    /// float, 6 mixed, 7 double, 8 continued (0 for buffers and
    /// samplers).
    pub return_type: u32,
    /// D3D_SRV_DIMENSION: 1 buffer, 2 1D, 3 1D array, 4 2D, 5 2D array,
    /// 6 2D MS, 7 2D MS array, 8 3D, 9 cube, 10 cube array, 11 buffer
    /// ex.
    pub dimension: u32,
    /// Samples (multisampled textures), a structured buffer's stride, or
    /// u32::MAX.
    pub samples: u32,
    pub bind_point: u32,
    pub bind_count: u32,
    /// D3D_SHADER_INPUT_FLAGS: 1 user packed, 2 comparison sampler, 4
    /// and 8 the texture's component count - 1.
    pub flags: u32,
}

/// What a container says about its program.
#[derive(Clone, Debug, PartialEq)]
pub struct Reflection {
    pub creator: String,
    /// The compile flags (D3DCOMPILE_*).
    pub flags: u32,
    pub stage: Stage,
    /// Shader model (major, minor).
    pub version: (u8, u8),
    pub cbuffers: Vec<CBuffer>,
    pub bindings: Vec<BoundResource>,
    pub inputs: Vec<SignatureElement>,
    pub outputs: Vec<SignatureElement>,
    /// A hull shader's patch constant outputs, a domain shader's inputs.
    pub patch: Vec<SignatureElement>,
    /// A compute shader's threads per group.
    pub thread_group: [u32; 3],
    /// A geometry shader's input primitive (D3D10_SB_PRIMITIVE, which is
    /// D3D_PRIMITIVE), output topology (D3D_PRIMITIVE_TOPOLOGY), most
    /// vertices emitted and instance count.
    pub gs_input_primitive: u32,
    pub gs_output_topology: u32,
    pub gs_max_output_vertices: u32,
    pub gs_instances: u32,
    /// A hull shader's control points (out; in for a domain shader),
    /// output primitive, partitioning and domain (D3D_TESSELLATOR_*).
    pub control_points: u32,
    pub hs_output_primitive: u32,
    pub hs_partitioning: u32,
    pub tessellator_domain: u32,
    /// Interface slots (IFCE).
    pub interface_slots: u32,
    /// The STAT chunk's words (29 or 37 of them; empty without one).
    pub stats: Vec<u32>,
    /// What the program needs of the device (the SFI0 chunk:
    /// D3D_SHADER_REQUIRES_*, 1 doubles, 2 early depth stencil, 4 UAVs
    /// at every stage, 8 64 UAVs, ...; 0 without one).
    pub requires: u64,
}

impl Default for Reflection {
    fn default() -> Self {
        Reflection {
            creator: String::new(),
            flags: 0,
            stage: Stage::Vertex,
            version: (5, 0),
            cbuffers: Vec::new(),
            bindings: Vec::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            patch: Vec::new(),
            thread_group: [0; 3],
            gs_input_primitive: 0,
            gs_output_topology: 0,
            gs_max_output_vertices: 0,
            gs_instances: 0,
            control_points: 0,
            hs_output_primitive: 0,
            hs_partitioning: 0,
            tessellator_domain: 0,
            interface_slots: 0,
            stats: Vec::new(),
            requires: 0,
        }
    }
}

/// STAT's words by meaning (Wine's d3dcompiler_parse_stat).
pub mod stat {
    pub const INSTRUCTIONS: usize = 0;
    pub const TEMP_REGISTERS: usize = 1;
    pub const DEFS: usize = 2;
    pub const DCLS: usize = 3;
    pub const FLOAT: usize = 4;
    pub const INT: usize = 5;
    pub const UINT: usize = 6;
    pub const STATIC_FLOW: usize = 7;
    pub const DYNAMIC_FLOW: usize = 8;
    pub const MACRO: usize = 9;
    pub const TEMP_ARRAYS: usize = 10;
    pub const ARRAY: usize = 11;
    pub const CUT: usize = 12;
    pub const EMIT: usize = 13;
    pub const TEXTURE_NORMAL: usize = 14;
    pub const TEXTURE_LOAD: usize = 15;
    pub const TEXTURE_COMP: usize = 16;
    pub const TEXTURE_BIAS: usize = 17;
    pub const TEXTURE_GRADIENT: usize = 18;
    pub const MOV: usize = 19;
    pub const MOVC: usize = 20;
    pub const CONVERSION: usize = 21;
    pub const BITWISE: usize = 22;
    pub const INPUT_PRIMITIVE: usize = 23;
    pub const GS_OUTPUT_TOPOLOGY: usize = 24;
    pub const GS_MAX_OUTPUT_VERTICES: usize = 25;
    pub const GATHER: usize = 26;
    pub const LOD: usize = 27;
    pub const SAMPLE_FREQUENCY: usize = 28;
    pub const GS_INSTANCES: usize = 29;
    pub const CONTROL_POINTS: usize = 30;
    pub const HS_OUTPUT_PRIMITIVE: usize = 31;
    pub const HS_PARTITIONING: usize = 32;
    pub const TESSELLATOR_DOMAIN: usize = 33;
    pub const BARRIER: usize = 34;
    pub const INTERLOCKED: usize = 35;
    pub const TEXTURE_STORE: usize = 36;

    use otw_shader::dxbc::op;

    /// The STAT chunk's words for a program chunk (SHDR/SHEX), counted as
    /// vkd3d-shader counts them (`tpf_write_stat`): every instruction and
    /// declaration, the most temporaries a phase declares, instructions
    /// by kind (and, bitwise only and, or, xor and not), and the geometry
    /// and tessellation declarations' values; 29 words for shader model
    /// 4, 37 from 5.
    pub fn count(code: &[u8]) -> alloc::vec::Vec<u32> {
        let word = |at: usize| code.get(4 * at..4 * at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let (version, length) = (word(0), word(1) as usize);
        let (program_type, major) = (version >> 16, (version >> 4) & 0xF);
        let mut w = alloc::vec![0u32; if major >= 5 { 37 } else { 29 }];
        let mut at = 2;
        while at < length.min(code.len() / 4) {
            let token = word(at);
            let opcode = (token & 0x7FF) as u16;
            if opcode == op::CUSTOMDATA {
                at += (word(at + 1) as usize).max(2);
                continue;
            }
            w[INSTRUCTIONS] += 1;
            let field = |value: u32| (token >> 11) & value;
            let kind = match opcode {
                op::MOV => Some(MOV),
                op::MOVC => Some(MOVC),
                op::FTOI | op::FTOU | op::UTOF | op::F32TOF16 | op::F16TOF32 => Some(CONVERSION),
                op::ADD | op::DIV | op::DP2 | op::DP3 | op::DP4 | op::EQ | op::EXP | op::FRC | op::GE | op::LT | op::MAD | op::MIN | op::MAX
                | op::MUL | op::NE | op::ROUND_NE | op::ROUND_NI | op::ROUND_PI | op::ROUND_Z | op::RSQ | op::SQRT | op::SINCOS | op::RCP => {
                    Some(FLOAT)
                }
                // itof counts as an integer instruction (the later entry of
                // vkd3d's table).
                op::IADD | op::IEQ | op::IGE | op::ILT | op::IMAD | op::IMAX | op::IMIN | op::IMUL | op::INE | op::INEG | op::ISHL | op::ISHR
                | op::ITOF => Some(INT),
                op::UDIV | op::ULT | op::UGE | op::UMUL | op::UMAX | op::UMIN | op::USHR => Some(UINT),
                op::EMIT | op::EMIT_STREAM => Some(EMIT),
                op::CUT | op::CUT_STREAM => Some(CUT),
                op::SAMPLE | op::SAMPLE_L => Some(TEXTURE_NORMAL),
                op::SAMPLE_C | op::SAMPLE_C_LZ => Some(TEXTURE_COMP),
                op::SAMPLE_D => Some(TEXTURE_GRADIENT),
                op::SAMPLE_B => Some(TEXTURE_BIAS),
                op::GATHER4 | op::GATHER4_PO => Some(GATHER),
                op::LOD => Some(LOD),
                op::LD | op::LD_MS | op::LD_UAV_TYPED | op::LD_RAW | op::LD_STRUCTURED => Some(TEXTURE_LOAD),
                op::STORE_UAV_TYPED | op::STORE_RAW | op::STORE_STRUCTURED => Some(TEXTURE_STORE),
                op::AND | op::OR | op::XOR | op::NOT => Some(BITWISE),
                op::ATOMIC_AND..=op::IMM_ATOMIC_UMIN => Some(INTERLOCKED),
                op::SYNC => Some(BARRIER),
                op::DCL_TEMPS => {
                    w[TEMP_REGISTERS] = w[TEMP_REGISTERS].max(word(at + 1));
                    None
                }
                op::DCL_GS_INPUT_PRIMITIVE => {
                    w[INPUT_PRIMITIVE] = field(0x3F);
                    None
                }
                op::DCL_GS_OUTPUT_PRIMITIVE_TOPOLOGY => {
                    w[GS_OUTPUT_TOPOLOGY] = field(0x7F);
                    None
                }
                op::DCL_MAX_OUTPUT_VERTEX_COUNT => {
                    w[GS_MAX_OUTPUT_VERTICES] = word(at + 1);
                    None
                }
                op::DCL_GS_INSTANCE_COUNT if major >= 5 => {
                    w[GS_INSTANCES] = word(at + 1);
                    None
                }
                op::DCL_TESS_DOMAIN if major >= 5 => {
                    w[TESSELLATOR_DOMAIN] = field(3);
                    None
                }
                op::DCL_TESS_PARTITIONING if major >= 5 => {
                    w[HS_PARTITIONING] = field(7);
                    None
                }
                op::DCL_TESS_OUTPUT_PRIMITIVE if major >= 5 => {
                    w[HS_OUTPUT_PRIMITIVE] = field(7);
                    None
                }
                // A hull shader's output points, a domain shader's input
                // points.
                op::DCL_OUTPUT_CONTROL_POINT_COUNT if major >= 5 && program_type == 3 => {
                    w[CONTROL_POINTS] = field(0x3F);
                    None
                }
                op::DCL_INPUT_CONTROL_POINT_COUNT if major >= 5 && program_type == 4 => {
                    w[CONTROL_POINTS] = field(0x3F);
                    None
                }
                _ => None,
            };
            if let Some(k) = kind {
                if k < w.len() {
                    w[k] += 1;
                }
            }
            // An instruction's length is in its token (bits 24 to 30).
            let n = ((token >> 24) & 0x7F) as usize;
            at += n.max(1);
        }
        w
    }
}

impl Reflection {
    /// A STAT count (0 when the container has none).
    pub fn stat(&self, index: usize) -> u32 {
        self.stats.get(index).copied().unwrap_or(0)
    }

    /// The program's version token (D3D11_SHADER_DESC::Version:
    /// program type << 16 | major << 4 | minor).
    pub fn version_token(&self) -> u32 {
        (program_type(self.stage) << 16) | (u32::from(self.version.0) << 4) | u32::from(self.version.1)
    }

    /// A constant buffer by name.
    pub fn cbuffer(&self, name: &str) -> Option<&CBuffer> {
        self.cbuffers.iter().find(|c| c.name == name)
    }

    /// A bound resource by name.
    pub fn binding(&self, name: &str) -> Option<&BoundResource> {
        self.bindings.iter().find(|b| b.name == name)
    }
}

/// D3D10_SB_TOKENIZED_PROGRAM_TYPE of a stage.
pub fn program_type(stage: Stage) -> u32 {
    match stage {
        Stage::Pixel => 0,
        Stage::Vertex => 1,
        Stage::Geometry => 2,
        Stage::Hull => 3,
        Stage::Domain => 4,
        Stage::Compute => 5,
    }
}

/// RDEF's word for a program type (the target's high half).
fn target_word(program_type: u32) -> u32 {
    match program_type {
        0 => 0xFFFF,
        1 => 0xFFFE,
        2 => 0x4753,
        3 => 0x4853,
        4 => 0x4453,
        _ => 0x4353,
    }
}

/// Reflect a DXBC container: its RDEF (when it has one), signatures,
/// declarations and STAT.
pub fn reflect(bytes: &[u8]) -> Result<Reflection, String> {
    let shader = Shader::parse(bytes)?;
    let mut r = Reflection { stage: shader.stage, version: shader.version, ..Reflection::default() };
    for (tag, data) in container(bytes)? {
        match &tag {
            b"RDEF" => {
                let d = parse_rdef(data)?;
                r.creator = d.creator;
                r.flags = d.flags;
                r.cbuffers = d.cbuffers;
                r.bindings = d.bindings;
            }
            b"STAT" => r.stats = data.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect(),
            b"SFI0" => {
                let mut bytes = [0u8; 8];
                let n = data.len().min(8);
                bytes[..n].copy_from_slice(&data[..n]);
                r.requires = u64::from_le_bytes(bytes);
            }
            _ => {}
        }
    }
    r.inputs = shader.inputs.clone();
    r.outputs = shader.outputs.clone();
    r.patch = shader.patch.clone();
    r.interface_slots = shader.classes.slots.iter().map(|s| s.span).sum();
    let p = shader.program();
    r.thread_group = p.thread_group;
    r.gs_input_primitive = p.input_primitive;
    r.gs_output_topology = p.output_topology;
    r.gs_max_output_vertices = p.max_output_vertices;
    r.gs_instances = p.gs_instances;
    r.control_points = if shader.stage == Stage::Domain { p.input_control_points } else { p.output_control_points };
    r.hs_output_primitive = p.output_primitive;
    r.hs_partitioning = p.partitioning;
    r.tessellator_domain = p.domain;
    Ok(r)
}

/// What an RDEF chunk holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rdef {
    pub creator: String,
    pub flags: u32,
    /// Program type word << 16 | major << 8 | minor.
    pub target: u32,
    pub cbuffers: Vec<CBuffer>,
    pub bindings: Vec<BoundResource>,
}

struct Reader<'a> {
    data: &'a [u8],
    sm5: bool,
}

impl Reader<'_> {
    fn u32(&self, at: usize) -> Result<u32, String> {
        self.data.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| format!("RDEF: truncated at {at}"))
    }

    fn string(&self, at: u32) -> Result<String, String> {
        let rest = self.data.get(at as usize..).ok_or("RDEF: string out of range")?;
        let end = rest.iter().position(|&c| c == 0).ok_or("RDEF: unterminated string")?;
        Ok(String::from_utf8_lossy(&rest[..end]).into_owned())
    }

    fn ty(&self, at: usize, depth: u32) -> Result<VarType, String> {
        if depth > 32 {
            return Err("RDEF: types nest too deep".into());
        }
        let (a, b, c) = (self.u32(at)?, self.u32(at + 4)?, self.u32(at + 8)?);
        let members_at = self.u32(at + 12)? as usize;
        let mut t = VarType {
            class: a as u16,
            kind: (a >> 16) as u16,
            rows: b as u16,
            columns: (b >> 16) as u16,
            elements: c as u16,
            ..VarType::default()
        };
        let count = (c >> 16) as usize;
        for i in 0..count.min(4096) {
            let m = members_at + 12 * i;
            let name = self.string(self.u32(m)?)?;
            let ty = self.ty(self.u32(m + 4)? as usize, depth + 1)?;
            t.members.push((name, self.u32(m + 8)?, ty));
        }
        if self.sm5 {
            let name_at = self.u32(at + 32)?;
            if name_at != 0 {
                t.name = Some(self.string(name_at)?);
            }
            let (subtype, base) = (self.u32(at + 16)? as usize, self.u32(at + 20)? as usize);
            if subtype != 0 {
                t.subtype = Some(Box::new(self.ty(subtype, depth + 1)?));
            }
            if base != 0 {
                t.base = Some(Box::new(self.ty(base, depth + 1)?));
            }
            let (count, list) = (self.u32(at + 24)? as usize, self.u32(at + 28)? as usize);
            for i in 0..count.min(256) {
                t.interfaces.push(self.ty(self.u32(list + 4 * i)? as usize, depth + 1)?);
            }
        }
        Ok(t)
    }
}

/// Parse an RDEF chunk.
pub fn parse_rdef(data: &[u8]) -> Result<Rdef, String> {
    let mut r = Reader { data, sm5: false };
    let target = r.u32(16)?;
    r.sm5 = (target & 0xFFFF) >= 0x500;
    let mut out = Rdef { creator: r.string(r.u32(24)?)?, flags: r.u32(20)?, target, ..Rdef::default() };
    let (bindings, bindings_at) = (r.u32(8)? as usize, r.u32(12)? as usize);
    for i in 0..bindings.min(4096) {
        let at = bindings_at + 32 * i;
        out.bindings.push(BoundResource {
            name: r.string(r.u32(at)?)?,
            input_type: r.u32(at + 4)?,
            return_type: r.u32(at + 8)?,
            dimension: r.u32(at + 12)?,
            samples: r.u32(at + 16)?,
            bind_point: r.u32(at + 20)?,
            bind_count: r.u32(at + 24)?,
            flags: r.u32(at + 28)?,
        });
    }
    let (buffers, buffers_at) = (r.u32(0)? as usize, r.u32(4)? as usize);
    let stride = if r.sm5 { 40 } else { 24 };
    for i in 0..buffers.min(4096) {
        let at = buffers_at + 24 * i;
        let mut cb = CBuffer { name: r.string(r.u32(at)?)?, size: r.u32(at + 12)?, flags: r.u32(at + 16)?, kind: r.u32(at + 20)?, variables: Vec::new() };
        let (count, vars_at) = (r.u32(at + 4)? as usize, r.u32(at + 8)? as usize);
        for k in 0..count.min(4096) {
            let v = vars_at + stride * k;
            let size = r.u32(v + 8)?;
            let default_at = r.u32(v + 20)? as usize;
            let default = if default_at == 0 {
                None
            } else {
                Some(data.get(default_at..default_at + size as usize).ok_or("RDEF: default value out of range")?.to_vec())
            };
            let mut var = Variable {
                name: r.string(r.u32(v)?)?,
                offset: r.u32(v + 4)?,
                size,
                flags: r.u32(v + 12)?,
                ty: r.ty(r.u32(v + 16)? as usize, 0)?,
                default,
                ..Variable::default()
            };
            if r.sm5 {
                var.texture = (r.u32(v + 24)?, r.u32(v + 28)?);
                var.sampler = (r.u32(v + 32)?, r.u32(v + 36)?);
            }
            cb.variables.push(var);
        }
        out.cbuffers.push(cb);
    }
    Ok(out)
}

/// An RDEF chunk being written: words with string offsets patched in at
/// the end.
struct Out {
    bytes: Vec<u8>,
    sm5: bool,
    /// (where, string).
    strings: Vec<(usize, String)>,
}

impl Out {
    fn reserve(&mut self, words: usize) -> usize {
        let at = self.bytes.len();
        self.bytes.resize(at + 4 * words, 0);
        at
    }

    fn set(&mut self, at: usize, v: u32) {
        self.bytes[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    fn string(&mut self, at: usize, s: &str) {
        self.strings.push((at, s.to_owned()));
    }

    fn ty(&mut self, t: &VarType) -> u32 {
        let at = self.reserve(if self.sm5 { 9 } else { 4 });
        self.set(at, u32::from(t.class) | (u32::from(t.kind) << 16));
        self.set(at + 4, u32::from(t.rows) | (u32::from(t.columns) << 16));
        self.set(at + 8, u32::from(t.elements) | ((t.members.len() as u32) << 16));
        if !t.members.is_empty() {
            let members = self.reserve(3 * t.members.len());
            self.set(at + 12, members as u32);
            for (i, (name, offset, ty)) in t.members.iter().enumerate() {
                let m = members + 12 * i;
                self.string(m, name);
                let ty_at = self.ty(ty);
                self.set(m + 4, ty_at);
                self.set(m + 8, *offset);
            }
        }
        if self.sm5 {
            if let Some(name) = &t.name {
                self.string(at + 32, name);
            }
            if let Some(sub) = &t.subtype {
                let sub_at = self.ty(sub);
                self.set(at + 16, sub_at);
            }
            if let Some(base) = &t.base {
                let base_at = self.ty(base);
                self.set(at + 20, base_at);
            }
            if !t.interfaces.is_empty() {
                let types: Vec<u32> = t.interfaces.iter().map(|i| self.ty(i)).collect();
                let list = self.reserve(types.len());
                for (i, ty) in types.iter().enumerate() {
                    self.set(list + 4 * i, *ty);
                }
                self.set(at + 24, types.len() as u32);
                self.set(at + 28, list as u32);
            }
        }
        at as u32
    }
}

/// An RDEF chunk of `r`'s creator, flags, constant buffers and bindings,
/// for a program of `program_type` (D3D10_SB_TOKENIZED_PROGRAM_TYPE: 0
/// pixel, 1 vertex, 2 geometry, 3 hull, 4 domain, 5 compute) and shader
/// model `major.minor`. Model 5 has the RD11 header and the longer
/// variables and types. [`parse_rdef`] reads it back as it was.
pub fn rdef(r: &Reflection, major: u32, minor: u32, program_type: u32) -> Vec<u8> {
    let sm5 = major >= 5;
    let mut o = Out { bytes: Vec::new(), sm5, strings: Vec::new() };
    let header = o.reserve(if sm5 { 15 } else { 7 });
    o.set(header, r.cbuffers.len() as u32);
    o.set(header + 8, r.bindings.len() as u32);
    o.set(header + 16, (target_word(program_type) << 16) | (major << 8) | minor);
    o.set(header + 20, r.flags);
    o.string(header + 24, &r.creator);
    if sm5 {
        for (i, v) in [0x3131_4452u32, 60, 24, 32, 40, 36, 12, 0].iter().enumerate() {
            o.set(header + 28 + 4 * i, *v);
        }
    }
    let bindings = o.reserve(8 * r.bindings.len());
    o.set(header + 12, bindings as u32);
    for (i, b) in r.bindings.iter().enumerate() {
        let at = bindings + 32 * i;
        o.string(at, &b.name);
        for (k, v) in [b.input_type, b.return_type, b.dimension, b.samples, b.bind_point, b.bind_count, b.flags].iter().enumerate() {
            o.set(at + 4 + 4 * k, *v);
        }
    }
    let buffers = o.reserve(6 * r.cbuffers.len());
    o.set(header + 4, buffers as u32);
    let stride = if sm5 { 10 } else { 6 };
    for (i, cb) in r.cbuffers.iter().enumerate() {
        let at = buffers + 24 * i;
        o.string(at, &cb.name);
        o.set(at + 4, cb.variables.len() as u32);
        o.set(at + 12, cb.size);
        o.set(at + 16, cb.flags);
        o.set(at + 20, cb.kind);
        let vars = o.reserve(stride * cb.variables.len());
        o.set(at + 8, vars as u32);
        for (k, v) in cb.variables.iter().enumerate() {
            let va = vars + 4 * stride * k;
            o.string(va, &v.name);
            o.set(va + 4, v.offset);
            o.set(va + 8, v.size);
            o.set(va + 12, v.flags);
            let ty = o.ty(&v.ty);
            o.set(va + 16, ty);
            if let Some(d) = &v.default {
                let d_at = o.bytes.len();
                o.bytes.extend_from_slice(d);
                while o.bytes.len() % 4 != 0 {
                    o.bytes.push(0);
                }
                o.set(va + 20, d_at as u32);
            }
            if sm5 {
                o.set(va + 24, v.texture.0);
                o.set(va + 28, v.texture.1);
                o.set(va + 32, v.sampler.0);
                o.set(va + 36, v.sampler.1);
            }
        }
    }
    // The strings, each once, after everything else.
    let mut placed: Vec<(String, u32)> = Vec::new();
    for (at, s) in core::mem::take(&mut o.strings) {
        let offset = match placed.iter().find(|(p, _)| *p == s) {
            Some((_, offset)) => *offset,
            None => {
                let offset = o.bytes.len() as u32;
                o.bytes.extend_from_slice(s.as_bytes());
                o.bytes.push(0);
                placed.push((s, offset));
                offset
            }
        };
        o.set(at, offset);
    }
    while o.bytes.len() % 4 != 0 {
        o.bytes.push(0xAB);
    }
    o.bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! files {
        ($($n:literal),*) => {
            const ALL: [&str; 25] = [$($n),*];
            fn bytes(name: &str) -> &'static [u8] {
                match name {
                    $($n => include_bytes!(concat!("../../../../otw-shader/src/dxbc/testdata/", $n, ".dxbc")),)*
                    _ => panic!("no test shader {name}"),
                }
            }
            fn source(name: &str) -> &'static str {
                match name {
                    $($n => include_str!(concat!("../../../../otw-shader/src/dxbc/testdata/", $n, ".hlsl")),)*
                    _ => panic!("no test shader {name}"),
                }
            }
        };
    }

    files!(
        "cs_gather", "cs_image", "ds_quad", "gs_quad", "gs_streams", "hs_even", "hs_odd", "hs_quad", "ps_colour", "ps_deriv",
        "ps_flow", "ps_gather", "ps_hdr", "ps_int", "ps_math", "ps_mip", "ps_resources", "ps_texture", "tri_ps", "tri_vs", "vs_clip",
        "vs_colour", "vs_index", "vs_point", "vs_transform"
    );

    fn testdata(name: &str) -> Reflection {
        reflect(bytes(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    fn rdef_of(name: &str) -> Vec<u8> {
        container(bytes(name)).unwrap().into_iter().find(|(t, _)| t == b"RDEF").unwrap().1.to_vec()
    }


    #[test]
    fn a_cbuffer_matrix_and_vector_from_vkd3ds_rdef() {
        let r = testdata("vs_transform");
        assert_eq!(r.stage, Stage::Vertex);
        assert_eq!(r.version, (4, 0));
        assert_eq!(r.version_token(), 0x10040);
        assert_eq!(r.creator, "vkd3d-shader 2.0");
        assert_eq!(r.cbuffers.len(), 1);
        let cb = r.cbuffer("Transform").unwrap();
        assert_eq!((cb.kind, cb.size), (0, 80));
        assert_eq!(cb.variables.len(), 2);
        let m = &cb.variables[0];
        assert_eq!((m.name.as_str(), m.offset, m.size, m.flags), ("world_view_proj", 0, 64, 2));
        // float4x4 by columns (class 3), float (3).
        assert_eq!((m.ty.class, m.ty.kind, m.ty.rows, m.ty.columns, m.ty.elements), (3, 3, 4, 4, 0));
        assert_eq!(m.ty.name, None, "model 4 types have no names");
        let t = &cb.variables[1];
        assert_eq!((t.name.as_str(), t.offset, t.size), ("tint", 64, 16));
        assert_eq!((t.ty.class, t.ty.kind, t.ty.rows, t.ty.columns), (1, 3, 1, 4));
        // The buffer bound at b0.
        let b = r.binding("Transform").unwrap();
        assert_eq!((b.input_type, b.bind_point, b.bind_count), (0, 0, 1));
        // Its signatures: POSITION, COLOR in; SV_Position, COLOR out.
        assert_eq!(r.inputs.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["POSITION", "COLOR"]);
        assert_eq!(r.outputs[0].system_value, 1);
        assert_eq!(r.stat(stat::INSTRUCTIONS), 37);
    }

    #[test]
    fn textures_and_samplers_with_their_slots() {
        let r = testdata("ps_resources");
        assert_eq!((r.stage, r.version), (Stage::Pixel, (4, 1)));
        assert!(r.cbuffers.is_empty());
        let s0 = r.binding("s0").unwrap();
        assert_eq!((s0.input_type, s0.bind_point, s0.bind_count), (3, 0, 1));
        let sc = r.binding("sc").unwrap();
        assert_eq!((sc.input_type, sc.bind_point), (3, 1));
        let t0 = r.binding("t0").unwrap();
        // A Texture2D of float4: texture, float, 2D, four components (as
        // vkd3d flags it: 13).
        assert_eq!((t0.input_type, t0.return_type, t0.dimension, t0.bind_point, t0.flags), (2, 5, 4, 0, 13));
        assert_eq!(t0.samples, u32::MAX);
    }

    #[test]
    fn a_compute_shaders_uavs_structured_element_and_thread_group() {
        let r = testdata("cs_image");
        assert_eq!((r.stage, r.version), (Stage::Compute, (5, 0)));
        assert_eq!(r.thread_group, [8, 8, 1]);
        let image = r.binding("image").unwrap();
        // RWTexture2D<float4> at u0: RW typed, float, 2D.
        assert_eq!((image.input_type, image.return_type, image.dimension, image.bind_point), (4, 5, 4, 0));
        let counts = r.binding("counts").unwrap();
        // RWStructuredBuffer<uint> at u1: stride 4 in `samples`.
        assert_eq!((counts.input_type, counts.return_type, counts.dimension, counts.samples, counts.bind_point), (6, 6, 1, 4, 1));
        let size = r.cbuffer("Size").unwrap();
        assert_eq!(size.variables[0].name, "size");
        assert_eq!(size.variables[0].ty.name.as_deref(), Some("uint2"));
        assert_eq!((size.variables[0].ty.class, size.variables[0].ty.kind, size.variables[0].ty.columns), (1, 19, 2));
        // The structured buffer's element type: a cbuffer of kind 3.
        let element = r.cbuffer("counts").unwrap();
        assert_eq!((element.kind, element.size), (3, 4));
        assert_eq!(element.variables[0].name, "$Element");
        assert_eq!(element.variables[0].ty.name.as_deref(), Some("uint"));
        assert_eq!(r.stat(stat::BARRIER), 1);
        assert_eq!(r.stat(stat::INTERLOCKED), 2);
    }

    #[test]
    fn a_geometry_shaders_streams_and_declarations() {
        let r = testdata("gs_streams");
        assert_eq!(r.stage, Stage::Geometry);
        assert_eq!(r.gs_input_primitive, 1);
        assert_eq!(r.gs_max_output_vertices, 4);
        // OSG5: the corners on stream 0, the centre on stream 1.
        let streams: Vec<(&str, u32)> = r.outputs.iter().map(|e| (e.name.as_str(), e.stream)).collect();
        assert!(streams.contains(&("SV_Position", 0)) && streams.contains(&("DATA", 1)), "{streams:?}");
        let q = testdata("gs_quad");
        assert_eq!((q.gs_input_primitive, q.gs_output_topology, q.gs_max_output_vertices), (1, 5, 4));
    }

    #[test]
    fn hull_and_domain_shaders_patch_signatures() {
        let h = testdata("hs_quad");
        assert_eq!(h.stage, Stage::Hull);
        assert!(!h.patch.is_empty());
        assert_eq!(h.tessellator_domain, 3);
        let d = testdata("ds_quad");
        assert_eq!(d.stage, Stage::Domain);
        assert!(d.patch.iter().any(|e| e.name.eq_ignore_ascii_case("SV_TessFactor")));
    }

    #[test]
    fn every_testdata_rdef_parses_and_writes_back_the_same() {
        for name in ALL {
            let theirs = parse_rdef(&rdef_of(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
            let r = testdata(name);
            let major = u32::from(r.version.0);
            let written = rdef(&r, major, u32::from(r.version.1), program_type(r.stage));
            let ours = parse_rdef(&written).unwrap_or_else(|e| panic!("{name}: ours: {e}"));
            assert_eq!(ours, theirs, "{name}");
            assert_eq!(written.len() % 4, 0);
            // The header's size words as fxc's (model 5).
            if major >= 5 {
                assert_eq!(&written[28..32], b"RD11");
                assert_eq!(u32::from_le_bytes(written[32..36].try_into().unwrap()), 60);
            }
        }
    }

    #[test]
    fn structs_arrays_and_defaults_round_trip() {
        let inner = VarType { class: 1, kind: 3, rows: 1, columns: 3, elements: 0, members: Vec::new(), name: Some("float3".into()), ..VarType::default() };
        let light = VarType {
            class: 5,
            kind: 0,
            rows: 1,
            columns: 7,
            elements: 4,
            members: vec![
                ("position".into(), 0, inner.clone()),
                ("range".into(), 12, VarType { class: 0, kind: 3, rows: 1, columns: 1, name: Some("float".into()), ..VarType::default() }),
                ("colour".into(), 16, inner),
            ],
            name: Some("Light".into()),
            ..VarType::default()
        };
        let r = Reflection {
            creator: "OTW HLSL compiler".into(),
            flags: 0x800,
            cbuffers: vec![CBuffer {
                name: "Lights".into(),
                kind: 0,
                size: 112,
                flags: 0,
                variables: vec![
                    Variable { name: "lights".into(), offset: 0, size: 108, flags: 2, ty: light.clone(), ..Variable::default() },
                    Variable {
                        name: "scale".into(),
                        offset: 108,
                        size: 4,
                        flags: 0,
                        ty: VarType { class: 0, kind: 3, rows: 1, columns: 1, name: Some("float".into()), ..VarType::default() },
                        default: Some(1f32.to_bits().to_le_bytes().to_vec()),
                        ..Variable::default()
                    },
                ],
            }],
            bindings: vec![BoundResource { name: "Lights".into(), bind_count: 1, bind_point: 2, ..BoundResource::default() }],
            ..Reflection::default()
        };
        let back = parse_rdef(&rdef(&r, 5, 0, 0)).unwrap();
        assert_eq!(back.creator, r.creator);
        assert_eq!(back.flags, 0x800);
        assert_eq!(back.target, 0xFFFF_0500);
        assert_eq!(back.cbuffers, r.cbuffers);
        assert_eq!(back.bindings, r.bindings);
        // Model 4: no type names, no texture/sampler ranges.
        let back = parse_rdef(&rdef(&r, 4, 0, 1)).unwrap();
        assert_eq!(back.target, 0xFFFE_0400);
        assert_eq!(back.cbuffers[0].variables[0].ty.members[1].0, "range");
        assert_eq!(back.cbuffers[0].variables[0].ty.name, None);
        assert_eq!(back.cbuffers[0].variables[1].default.as_deref(), Some(&1f32.to_bits().to_le_bytes()[..]));
    }

    #[test]
    fn a_container_without_rdef_still_reflects_its_signatures() {
        let source = "float4 main(float4 p : POSITION) : SV_Position { return p; }";
        let code = super::super::compile(source, &[], "main", "vs_4_0", 0).unwrap();
        // The same container with its RDEF chunk renamed.
        let chunks: Vec<([u8; 4], Vec<u8>)> =
            container(&code).unwrap().into_iter().map(|(t, d)| (if &t == b"RDEF" { *b"XXXX" } else { t }, d.to_vec())).collect();
        let code = super::super::dxbc::container(&chunks);
        let r = reflect(&code).unwrap();
        assert_eq!(r.inputs.len(), 1);
        assert_eq!(r.outputs[0].name, "SV_Position");
        assert!(r.cbuffers.is_empty() && r.bindings.is_empty());
        assert_eq!(r.creator, "");
    }

    /// What two compilers must agree on about a type (not its name: vkd3d
    /// names model 5 types as fxc does, but model 4 has none).
    fn shape(t: &VarType) -> (u16, u16, u16, u16, u16, Vec<(String, u32, (u16, u16, u16, u16, u16))>) {
        let members = t.members.iter().map(|(n, o, m)| (n.clone(), *o, (m.class, m.kind, m.rows, m.columns, m.elements))).collect();
        (t.class, t.kind, t.rows, t.columns, t.elements, members)
    }

    #[test]
    fn otws_rdef_says_what_vkd3ds_says_of_the_same_hlsl() {
        for name in ALL {
            let source = source(name);
            let target = source.trim_start_matches("// ").split(':').next().unwrap();
            if target.starts_with("hs") || target.starts_with("ds") {
                continue;
            }
            let code = super::super::compile(source, &[], "main", target, 0).unwrap_or_else(|e| panic!("{name}: {e}"));
            let ours = reflect(&code).unwrap();
            let theirs = testdata(name);
            assert_eq!(ours.creator, "OTW HLSL compiler");
            assert_eq!(ours.bindings.len(), theirs.bindings.len(), "{name}: {:?} vs {:?}", ours.bindings, theirs.bindings);
            for t in &theirs.bindings {
                let o = ours.binding(&t.name).unwrap_or_else(|| panic!("{name}: no binding {}", t.name));
                // The flags too: user packed (1) where the program
                // placed it, a texture's components, a comparison.
                let key = |b: &BoundResource| (b.input_type, b.return_type, b.dimension, b.bind_point, b.bind_count, b.flags);
                // vkd3d leaves out the comparison sampler flag (2) that fxc
                // sets.
                let flags = if t.input_type == 3 { o.flags & !2 } else { o.flags };
                assert_eq!(key(&BoundResource { flags, ..o.clone() }), key(t), "{name}: {}", t.name);
                if t.input_type != 3 && t.input_type != 0 {
                    assert_eq!(o.samples, t.samples, "{name}: {}", t.name);
                }
            }
            assert_eq!(ours.cbuffers.len(), theirs.cbuffers.len(), "{name}");
            for t in &theirs.cbuffers {
                let o = ours.cbuffer(&t.name).unwrap_or_else(|| panic!("{name}: no cbuffer {}", t.name));
                assert_eq!((o.kind, o.size, o.variables.len()), (t.kind, t.size, t.variables.len()), "{name}: {}", t.name);
                for (ov, tv) in o.variables.iter().zip(&t.variables) {
                    assert_eq!((&ov.name, ov.offset, ov.size, ov.flags), (&tv.name, tv.offset, tv.size, tv.flags), "{name}: {}", t.name);
                    assert_eq!(shape(&ov.ty), shape(&tv.ty), "{name}: {}", tv.name);
                    if ours.version.0 >= 5 {
                        assert_eq!(ov.ty.name, tv.ty.name, "{name}: {}", tv.name);
                    }
                }
            }
        }
    }

    #[test]
    fn stat_counts_what_vkd3d_counted_in_every_testdata_shader() {
        for name in ALL {
            let chunks = container(bytes(name)).unwrap();
            let code = chunks.iter().find(|(t, _)| t == b"SHDR" || t == b"SHEX").unwrap().1;
            let theirs: Vec<u32> = testdata(name).stats;
            let ours = stat::count(code);
            assert_eq!(ours.len(), theirs.len(), "{name}");
            for (k, (o, t)) in ours.iter().zip(&theirs).enumerate() {
                // vkd3d-shader 2.0, which compiled them, left the geometry
                // shader's input primitive and output topology at 0;
                // later versions count them as fxc does.
                if matches!(k, stat::INPUT_PRIMITIVE | stat::GS_OUTPUT_TOPOLOGY) && name.starts_with("gs") {
                    continue;
                }
                // Nor did it fill the tessellation words (control points,
                // output primitive, partitioning, domain).
                if (stat::CONTROL_POINTS..=stat::TESSELLATOR_DOMAIN).contains(&k) {
                    continue;
                }
                assert_eq!(o, t, "{name}: STAT word {k}: {ours:?} / {theirs:?}");
            }
        }
        // ps_int: two xors are its bitwise instructions (shifts and
        // countbits are not).
        assert_eq!(testdata("ps_int").stat(stat::BITWISE), 2);
        assert_eq!(stat::count(container(bytes("gs_quad")).unwrap().iter().find(|(t, _)| t == b"SHDR").unwrap().1)[stat::GS_OUTPUT_TOPOLOGY], 5);
    }

    #[test]
    fn otw_compiled_shaders_carry_a_stat_chunk() {
        let source = "uint4 main(nointerpolation uint4 a : A) : SV_Target { return (a & 3) | (a ^ 5) + countbits(a.x); }";
        let code = super::super::compile(source, &[], "main", "ps_5_0", 0).unwrap();
        let r = reflect(&code).unwrap();
        assert_eq!(r.stats.len(), 37);
        assert_eq!(r.stats, stat::count(container(&code).unwrap().iter().find(|(t, _)| t == b"SHEX").unwrap().1));
        // and, xor, or.
        assert_eq!(r.stat(stat::BITWISE), 3, "{:?}", r.stats);
        assert!(r.stat(stat::INSTRUCTIONS) > 4);
        let code = super::super::compile(include_str!("../../../../otw-shader/src/dxbc/testdata/hs_quad.hlsl"), &[], "main", "hs_5_0", 0).unwrap();
        let r = reflect(&code).unwrap();
        assert_eq!(
            [r.stat(stat::CONTROL_POINTS), r.stat(stat::HS_OUTPUT_PRIMITIVE), r.stat(stat::HS_PARTITIONING), r.stat(stat::TESSELLATOR_DOMAIN)],
            [4, 3, 1, 3]
        );
    }

    #[test]
    fn what_a_program_requires_is_in_its_sfi0() {
        let ps = "[earlydepthstencil] float4 main() : SV_Target { return 1; }";
        let r = reflect(&super::super::compile(ps, &[], "main", "ps_5_0", 0).unwrap()).unwrap();
        assert_eq!(r.requires, 2);
        let vs = "RWBuffer<uint> hits : register(u9); float4 main(uint id : SV_VertexID) : SV_Position { hits[id] = 1; return 0; }";
        let r = reflect(&super::super::compile(vs, &[], "main", "vs_5_0", 0).unwrap()).unwrap();
        assert_eq!(r.requires, 4 | 8);
        let plain = reflect(&super::super::compile("float4 main() : SV_Target { return 1; }", &[], "main", "ps_5_0", 0).unwrap()).unwrap();
        assert_eq!(plain.requires, 0);
        // A container with no SFI0: nothing required.
        assert_eq!(testdata("ps_int").requires, 0);
    }

    #[test]
    fn default_values_and_user_packed_bindings_as_vkd3d_writes_them() {
        let source = include_str!("testdata/ps_defaults.hlsl");
        let theirs = reflect(include_bytes!("testdata/ps_defaults.dxbc")).unwrap();
        let ours = reflect(&super::super::compile(source, &[], "main", "ps_5_0", 0).unwrap()).unwrap();
        for t in &theirs.cbuffers {
            let o = ours.cbuffer(&t.name).unwrap_or_else(|| panic!("no {}", t.name));
            let named = |c: &CBuffer| c.variables.iter().map(|v| (v.name.clone(), v.offset, v.size, v.default.clone())).collect::<Vec<_>>();
            assert_eq!(named(o), named(t), "{}", t.name);
        }
        let float = |b: &[u8], k: usize| f32::from_le_bytes(b[4 * k..4 * k + 4].try_into().unwrap());
        let globals = theirs.cbuffer("$Globals").unwrap();
        // float4x4 m = { 1, ..., 16 }, by columns: the first register 1, 2,
        // 3, 4, the second 5, 6, 7, 8.
        let m = globals.variables.iter().find(|v| v.name == "m").unwrap().default.clone().unwrap();
        assert_eq!([float(&m, 0), float(&m, 1), float(&m, 4)], [1.0, 2.0, 5.0]);
        assert!(globals.variables.iter().find(|v| v.name == "plain").unwrap().default.is_none());
        let flags = |r: &Reflection, n: &str| r.binding(n).unwrap().flags;
        for n in ["samp", "tex", "$Globals", "Tint"] {
            assert_eq!(flags(&ours, n), flags(&theirs, n), "{n}");
        }
        // Placed by the program: samp (s2) and Tint (b1); tex and $Globals
        // by the compiler.
        assert_eq!([flags(&ours, "samp"), flags(&ours, "tex"), flags(&ours, "$Globals"), flags(&ours, "Tint")], [1, 12, 0, 1]);
    }

    #[test]
    fn a_matrix_default_by_rows_and_by_columns() {
        // float2x3: initializer values 1..6; value k goes to row k % 2,
        // column k / 2.
        let source = "float2x3 c = { 1, 2, 3, 4, 5, 6 }; row_major float2x3 r = { 1, 2, 3, 4, 5, 6 };
            float4 main() : SV_Target { return c[1].x + r[1].y; }";
        let ours = reflect(&super::super::compile(source, &[], "main", "ps_5_0", 0).unwrap()).unwrap();
        let globals = ours.cbuffer("$Globals").unwrap();
        let words = |n: &str| -> Vec<f32> {
            let d = globals.variables.iter().find(|v| v.name == n).unwrap().default.clone().unwrap();
            d.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect()
        };
        // By columns: column j in register j, its rows .x and .y.
        assert_eq!(words("c"), [1.0, 2.0, 0.0, 0.0, 3.0, 4.0, 0.0, 0.0, 5.0, 6.0]);
        // By rows: row 0 (values 0, 2, 4), then row 1.
        assert_eq!(words("r"), [1.0, 3.0, 5.0, 0.0, 2.0, 4.0, 6.0]);
    }

    #[test]
    fn a_compiled_compute_shader_reflects_its_buffers_resources_and_uavs() {
        let source = "
            struct Particle { float3 position; float2 uv; float life; };
            cbuffer Frame : register(b1) { float4x4 view; float time; uint count; };
            float scale;
            Texture2D<float4> colours : register(t2);
            SamplerComparisonState shadow : register(s3);
            StructuredBuffer<Particle> particles : register(t0);
            RWTexture2D<float> heights : register(u1);
            RWStructuredBuffer<uint> hits : register(u0);
            [numthreads(4, 2, 1)]
            void main(uint3 id : SV_DispatchThreadID)
            {
                Particle p = particles[id.x];
                float4 c = colours.SampleCmpLevelZero(shadow, p.uv, p.life);
                heights[id.xy] = c.x * time * scale + p.position.y;
                InterlockedAdd(hits[0], count);
            }";
        let code = super::super::compile(source, &[], "main", "cs_5_0", 0x800).unwrap();
        let r = reflect(&code).unwrap();
        assert_eq!(r.flags, 0x800);
        assert_eq!(r.thread_group, [4, 2, 1]);
        let names: Vec<&str> = r.bindings.iter().map(|b| b.name.as_str()).collect();
        // Samplers, then shader resources, UAVs, constant buffers.
        assert_eq!(names, ["shadow", "colours", "particles", "heights", "hits", "Frame", "$Globals"]);
        let b = |n: &str| r.binding(n).unwrap().clone();
        // A comparison sampler (2) placed by the program (1).
        assert_eq!((b("shadow").input_type, b("shadow").bind_point, b("shadow").flags), (3, 3, 3));
        assert_eq!((b("colours").input_type, b("colours").return_type, b("colours").dimension, b("colours").bind_point), (2, 5, 4, 2));
        // StructuredBuffer<Particle>: structured, mixed, buffer, stride 24.
        assert_eq!((b("particles").input_type, b("particles").return_type, b("particles").dimension, b("particles").samples), (5, 6, 1, 24));
        // RWTexture2D<float>: RW typed, float, 2D, one component.
        assert_eq!((b("heights").input_type, b("heights").return_type, b("heights").dimension, b("heights").flags, b("heights").bind_point), (4, 5, 4, 1, 1));
        assert_eq!((b("hits").input_type, b("hits").samples, b("hits").bind_point), (6, 4, 0));
        assert_eq!((b("Frame").input_type, b("Frame").bind_point), (0, 1));
        // $Globals goes to the first free slot.
        assert_eq!(b("$Globals").bind_point, 0);
        let frame = r.cbuffer("Frame").unwrap();
        assert_eq!((frame.kind, frame.size), (0, 80));
        let v: Vec<(&str, u32, u32, u32)> = frame.variables.iter().map(|v| (v.name.as_str(), v.offset, v.size, v.flags)).collect();
        // `view` is never read: not marked used.
        assert_eq!(v, [("view", 0, 64, 0), ("time", 64, 4, 2), ("count", 68, 4, 2)]);
        assert_eq!((frame.variables[0].ty.class, frame.variables[0].ty.name.as_deref()), (3, Some("float4x4")));
        assert_eq!((frame.variables[2].ty.kind, frame.variables[2].ty.name.as_deref()), (19, Some("uint")));
        let globals = r.cbuffer("$Globals").unwrap();
        assert_eq!((globals.size, globals.variables[0].name.as_str(), globals.variables[0].flags), (16, "scale", 2));
        // The structured buffer's element: Particle, its members placed
        // four bytes a component (in a cbuffer `uv` would start a
        // register, at 16).
        let element = r.cbuffer("particles").unwrap();
        assert_eq!((element.kind, element.size, element.variables[0].name.as_str()), (3, 24, "$Element"));
        let p = &element.variables[0].ty;
        assert_eq!((p.class, p.name.as_deref()), (5, Some("Particle")));
        let members: Vec<(&str, u32, u16)> = p.members.iter().map(|(n, o, t)| (n.as_str(), *o, t.columns)).collect();
        assert_eq!(members, [("position", 0, 3), ("uv", 12, 2), ("life", 20, 1)]);
        assert_eq!(r.cbuffer("hits").unwrap().variables[0].ty.name.as_deref(), Some("uint"));
    }

    // #418: fxc's output of testdata/fxc/*.hlsl, compiled on Windows,
    // with what fxc's listing and D3DReflect said of it beside it.
    const FXC_LIGHT: &[u8] = include_bytes!("testdata/fxc/iface_light.dxbc");
    const FXC_ARRAY: &[u8] = include_bytes!("testdata/fxc/iface_array.dxbc");
    const FXC_MULTI: &[u8] = include_bytes!("testdata/fxc/iface_multi.dxbc");
    const FXC_UNUSED: &[u8] = include_bytes!("testdata/fxc/iface_unused.dxbc");

    fn named(name: &str, class: u16) -> VarType {
        VarType { class, rows: 1, name: Some(name.into()), ..VarType::default() }
    }

    #[test]
    fn fxcs_interface_pointers_and_classes_in_rdef() {
        let r = reflect(FXC_LIGHT).unwrap();
        assert_eq!(r.creator, "Microsoft (R) HLSL Shader Compiler 10.1");
        assert_eq!(r.interface_slots, 1);
        // The interface variables are in $ThisPointer (D3D_CT_INTERFACE_
        // POINTERS), their offsets and sizes in slots, flags used and
        // D3D_SVF_INTERFACE_POINTER.
        let this = &r.cbuffers[0];
        assert_eq!((this.name.as_str(), this.kind, this.size), ("$ThisPointer", 2, 16));
        let light = &this.variables[0];
        assert_eq!((light.name.as_str(), light.offset, light.size, light.flags), ("g_light", 0, 1, 6));
        // D3D_SVC_INTERFACE_POINTER of D3D_SVT_INTERFACE_POINTER, 1 x 4,
        // its subtype the interface class (D3D_SVC_INTERFACE_CLASS, 1 x 0).
        let ilight = named("ILight", 6);
        assert_eq!(light.ty, VarType { class: 7, kind: 37, rows: 1, columns: 4, name: Some("ILight".into()), subtype: Some(Box::new(ilight.clone())), ..VarType::default() });
        // A class is a struct (class 5, void) whose columns are its
        // floats, with the interfaces it implements.
        let sun = &r.cbuffers[1].variables[1].ty;
        assert_eq!((sun.class, sun.kind, sun.columns, sun.name.as_deref()), (5, 0, 6, Some("Directional")));
        assert_eq!(sun.interfaces, [ilight.clone()]);
        assert_eq!(sun.base, None);

        // A derived class: its base class (fields as the member $super),
        // no interfaces of its own; an interface array's elements.
        let r = reflect(FXC_ARRAY).unwrap();
        assert_eq!(r.interface_slots, 4);
        assert_eq!(r.cbuffers[0].variables[0].ty.elements, 3);
        assert_eq!(r.cbuffers[0].variables[1].offset, 3);
        let spot = &r.cbuffers[1].variables[1].ty;
        assert_eq!(spot.name.as_deref(), Some("Spot"));
        assert!(spot.interfaces.is_empty());
        let base = spot.base.as_deref().unwrap();
        assert_eq!(base.name.as_deref(), Some("Directional"));
        assert_eq!(base.interfaces, [ilight]);
        assert_eq!(spot.members[0].0, "$super");
        assert_eq!(&spot.members[0].2, base);
        // A class with a texture: its variable's first texture and sampler.
        let textured = &r.cbuffers[1].variables[3];
        assert_eq!((textured.texture, textured.sampler), ((0, 1), (0, 1)));

        // Two interfaces of one class, in their order.
        let r = reflect(FXC_MULTI).unwrap();
        let affine = &r.cbuffers[0].variables[0].ty;
        assert_eq!(affine.interfaces, [named("IScale", 6), named("IOffset", 6)]);
        // A class used without an interface variable keeps its interface.
        let r = reflect(FXC_UNUSED).unwrap();
        assert_eq!(r.interface_slots, 0);
        assert_eq!(r.cbuffers[0].variables[0].ty.interfaces, [named("IShade", 6)]);
    }

    #[test]
    fn fxcs_rdef_with_interfaces_writes_back_the_same() {
        for (name, code) in [("light", FXC_LIGHT), ("array", FXC_ARRAY), ("multi", FXC_MULTI), ("unused", FXC_UNUSED)] {
            let chunk = container(code).unwrap().into_iter().find(|(t, _)| t == b"RDEF").unwrap().1.to_vec();
            let theirs = parse_rdef(&chunk).unwrap();
            let r = reflect(code).unwrap();
            let ours = parse_rdef(&rdef(&r, 5, 0, 0)).unwrap();
            assert_eq!(ours.cbuffers, theirs.cbuffers, "{name}");
            assert_eq!(ours.bindings, theirs.bindings, "{name}");
        }
    }

    #[test]
    fn fxcs_classes_and_interface_slots_as_its_listing_has_them() {
        // fxc's listing of iface_array (testdata/fxc/iface_array.asm):
        // class types Spot 0, Directional 1, Textured 2, Plain 3; the
        // instances' type, constant buffer, offset, texture and sampler
        // ("-" is 0xFFFF); slots 0-2 take Spot and Directional through
        // tables 0 and 1, slot 3 Textured and Plain through 2 and 3.
        let classes = Shader::parse(FXC_ARRAY).unwrap().classes;
        let types: Vec<(&str, u32)> = classes.types.iter().map(|(n, i)| (n.as_str(), *i)).collect();
        assert_eq!(types, [("Spot", 0), ("Directional", 1), ("Textured", 2), ("Plain", 3)]);
        let instances: Vec<(&str, u32, [u32; 4])> = classes.instances.iter().map(|i| (i.name.as_str(), i.type_id, i.data)).collect();
        assert_eq!(
            instances,
            [("g_textured", 2, [0, 5, 0, 0]), ("g_dir", 1, [0, 0, 0xFFFF, 0xFFFF]), ("g_spot", 0, [0, 2, 0xFFFF, 0xFFFF]), ("g_plain", 3, [0, 4, 0xFFFF, 0xFFFF])]
        );
        let slots: Vec<(u32, u32, Vec<(u32, u32)>)> = classes.slots.iter().map(|s| (s.first, s.span, s.tables.clone())).collect();
        assert_eq!(slots, [(0, 3, vec![(0, 0), (1, 1)]), (3, 1, vec![(2, 2), (3, 3)])]);
        assert_eq!(classes.table(1, "Directional"), Some(1));
        assert_eq!(classes.table(3, "Plain"), Some(3));
    }

    #[test]
    fn broken_chunks_are_errors_not_panics() {
        assert!(parse_rdef(&[]).is_err());
        let mut d = rdef_of("vs_transform");
        // The variable offset past the end.
        let cb_at = u32::from_le_bytes(d[4..8].try_into().unwrap()) as usize;
        d[cb_at + 8..cb_at + 12].copy_from_slice(&0xFFFF_0000u32.to_le_bytes());
        assert!(parse_rdef(&d).is_err());
        assert!(reflect(b"DXBC").is_err());
    }
}
