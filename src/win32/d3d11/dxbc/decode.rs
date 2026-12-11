//! The program's tokens decoded into instructions with resolved operands
//! and jump targets.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// Opcode numbers (D3D10_SB_OPCODE_TYPE, D3D11_SB_OPCODE_TYPE).
#[allow(dead_code)]
pub mod op {
    pub const ADD: u16 = 0;
    pub const AND: u16 = 1;
    pub const BREAK: u16 = 2;
    pub const BREAKC: u16 = 3;
    pub const CALL: u16 = 4;
    pub const CALLC: u16 = 5;
    pub const CASE: u16 = 6;
    pub const CONTINUE: u16 = 7;
    pub const CONTINUEC: u16 = 8;
    pub const CUT: u16 = 9;
    pub const DEFAULT: u16 = 10;
    pub const DERIV_RTX: u16 = 11;
    pub const DERIV_RTY: u16 = 12;
    pub const DISCARD: u16 = 13;
    pub const DIV: u16 = 14;
    pub const DP2: u16 = 15;
    pub const DP3: u16 = 16;
    pub const DP4: u16 = 17;
    pub const ELSE: u16 = 18;
    pub const EMIT: u16 = 19;
    pub const EMITTHENCUT: u16 = 20;
    pub const ENDIF: u16 = 21;
    pub const ENDLOOP: u16 = 22;
    pub const ENDSWITCH: u16 = 23;
    pub const EQ: u16 = 24;
    pub const EXP: u16 = 25;
    pub const FRC: u16 = 26;
    pub const FTOI: u16 = 27;
    pub const FTOU: u16 = 28;
    pub const GE: u16 = 29;
    pub const IADD: u16 = 30;
    pub const IF: u16 = 31;
    pub const IEQ: u16 = 32;
    pub const IGE: u16 = 33;
    pub const ILT: u16 = 34;
    pub const IMAD: u16 = 35;
    pub const IMAX: u16 = 36;
    pub const IMIN: u16 = 37;
    pub const IMUL: u16 = 38;
    pub const INE: u16 = 39;
    pub const INEG: u16 = 40;
    pub const ISHL: u16 = 41;
    pub const ISHR: u16 = 42;
    pub const ITOF: u16 = 43;
    pub const LABEL: u16 = 44;
    pub const LD: u16 = 45;
    pub const LD_MS: u16 = 46;
    pub const LOG: u16 = 47;
    pub const LOOP: u16 = 48;
    pub const LT: u16 = 49;
    pub const MAD: u16 = 50;
    pub const MIN: u16 = 51;
    pub const MAX: u16 = 52;
    pub const CUSTOMDATA: u16 = 53;
    pub const MOV: u16 = 54;
    pub const MOVC: u16 = 55;
    pub const MUL: u16 = 56;
    pub const NE: u16 = 57;
    pub const NOP: u16 = 58;
    pub const NOT: u16 = 59;
    pub const OR: u16 = 60;
    pub const RESINFO: u16 = 61;
    pub const RET: u16 = 62;
    pub const RETC: u16 = 63;
    pub const ROUND_NE: u16 = 64;
    pub const ROUND_NI: u16 = 65;
    pub const ROUND_PI: u16 = 66;
    pub const ROUND_Z: u16 = 67;
    pub const RSQ: u16 = 68;
    pub const SAMPLE: u16 = 69;
    pub const SAMPLE_C: u16 = 70;
    pub const SAMPLE_C_LZ: u16 = 71;
    pub const SAMPLE_L: u16 = 72;
    pub const SAMPLE_D: u16 = 73;
    pub const SAMPLE_B: u16 = 74;
    pub const SQRT: u16 = 75;
    pub const SWITCH: u16 = 76;
    pub const SINCOS: u16 = 77;
    pub const UDIV: u16 = 78;
    pub const ULT: u16 = 79;
    pub const UGE: u16 = 80;
    pub const UMUL: u16 = 81;
    pub const UMAD: u16 = 82;
    pub const UMAX: u16 = 83;
    pub const UMIN: u16 = 84;
    pub const USHR: u16 = 85;
    pub const UTOF: u16 = 86;
    pub const XOR: u16 = 87;
    pub const DCL_RESOURCE: u16 = 88;
    pub const DCL_CONSTANT_BUFFER: u16 = 89;
    pub const DCL_SAMPLER: u16 = 90;
    pub const DCL_GS_OUTPUT_PRIMITIVE_TOPOLOGY: u16 = 92;
    pub const DCL_GS_INPUT_PRIMITIVE: u16 = 93;
    pub const DCL_MAX_OUTPUT_VERTEX_COUNT: u16 = 94;
    pub const DCL_INPUT: u16 = 95;
    pub const DCL_INPUT_SGV: u16 = 96;
    pub const DCL_INPUT_SIV: u16 = 97;
    pub const DCL_INPUT_PS: u16 = 98;
    pub const DCL_INPUT_PS_SGV: u16 = 99;
    pub const DCL_INPUT_PS_SIV: u16 = 100;
    pub const DCL_OUTPUT: u16 = 101;
    pub const DCL_OUTPUT_SGV: u16 = 102;
    pub const DCL_OUTPUT_SIV: u16 = 103;
    pub const DCL_TEMPS: u16 = 104;
    pub const DCL_INDEXABLE_TEMP: u16 = 105;
    pub const DCL_GLOBAL_FLAGS: u16 = 106;
    pub const LOD: u16 = 108;
    pub const GATHER4: u16 = 109;
    pub const SAMPLE_POS: u16 = 110;
    pub const SAMPLE_INFO: u16 = 111;
    pub const HS_DECLS: u16 = 113;
    pub const HS_CONTROL_POINT_PHASE: u16 = 114;
    pub const HS_FORK_PHASE: u16 = 115;
    pub const HS_JOIN_PHASE: u16 = 116;
    pub const EMIT_STREAM: u16 = 117;
    pub const CUT_STREAM: u16 = 118;
    pub const EMITTHENCUT_STREAM: u16 = 119;
    pub const INTERFACE_CALL: u16 = 120;
    pub const BUFINFO: u16 = 121;
    pub const DERIV_RTX_COARSE: u16 = 122;
    pub const DERIV_RTX_FINE: u16 = 123;
    pub const DERIV_RTY_COARSE: u16 = 124;
    pub const DERIV_RTY_FINE: u16 = 125;
    pub const GATHER4_C: u16 = 126;
    pub const GATHER4_PO: u16 = 127;
    pub const GATHER4_PO_C: u16 = 128;
    pub const RCP: u16 = 129;
    pub const F32TOF16: u16 = 130;
    pub const F16TOF32: u16 = 131;
    pub const UADDC: u16 = 132;
    pub const USUBB: u16 = 133;
    pub const COUNTBITS: u16 = 134;
    pub const FIRSTBIT_HI: u16 = 135;
    pub const FIRSTBIT_LO: u16 = 136;
    pub const FIRSTBIT_SHI: u16 = 137;
    pub const UBFE: u16 = 138;
    pub const IBFE: u16 = 139;
    pub const BFI: u16 = 140;
    pub const BFREV: u16 = 141;
    pub const SWAPC: u16 = 142;
    pub const DCL_STREAM: u16 = 143;
    pub const DCL_FUNCTION_BODY: u16 = 144;
    pub const DCL_FUNCTION_TABLE: u16 = 145;
    pub const DCL_INTERFACE: u16 = 146;
    pub const DCL_INPUT_CONTROL_POINT_COUNT: u16 = 147;
    pub const DCL_OUTPUT_CONTROL_POINT_COUNT: u16 = 148;
    pub const DCL_TESS_DOMAIN: u16 = 149;
    pub const DCL_TESS_PARTITIONING: u16 = 150;
    pub const DCL_TESS_OUTPUT_PRIMITIVE: u16 = 151;
    pub const DCL_HS_MAX_TESSFACTOR: u16 = 152;
    pub const DCL_HS_FORK_PHASE_INSTANCE_COUNT: u16 = 153;
    pub const DCL_HS_JOIN_PHASE_INSTANCE_COUNT: u16 = 154;
    pub const DCL_THREAD_GROUP: u16 = 155;
    pub const DCL_UAV_TYPED: u16 = 156;
    pub const DCL_UAV_RAW: u16 = 157;
    pub const DCL_UAV_STRUCTURED: u16 = 158;
    pub const DCL_TGSM_RAW: u16 = 159;
    pub const DCL_TGSM_STRUCTURED: u16 = 160;
    pub const DCL_RESOURCE_RAW: u16 = 161;
    pub const DCL_RESOURCE_STRUCTURED: u16 = 162;
    pub const LD_UAV_TYPED: u16 = 163;
    pub const STORE_UAV_TYPED: u16 = 164;
    pub const LD_RAW: u16 = 165;
    pub const STORE_RAW: u16 = 166;
    pub const LD_STRUCTURED: u16 = 167;
    pub const STORE_STRUCTURED: u16 = 168;
    pub const ATOMIC_AND: u16 = 169;
    pub const ATOMIC_OR: u16 = 170;
    pub const ATOMIC_XOR: u16 = 171;
    pub const ATOMIC_CMP_STORE: u16 = 172;
    pub const ATOMIC_IADD: u16 = 173;
    pub const ATOMIC_IMAX: u16 = 174;
    pub const ATOMIC_IMIN: u16 = 175;
    pub const ATOMIC_UMAX: u16 = 176;
    pub const ATOMIC_UMIN: u16 = 177;
    pub const IMM_ATOMIC_ALLOC: u16 = 178;
    pub const IMM_ATOMIC_CONSUME: u16 = 179;
    pub const IMM_ATOMIC_IADD: u16 = 180;
    pub const IMM_ATOMIC_AND: u16 = 181;
    pub const IMM_ATOMIC_OR: u16 = 182;
    pub const IMM_ATOMIC_XOR: u16 = 183;
    pub const IMM_ATOMIC_EXCH: u16 = 184;
    pub const IMM_ATOMIC_CMP_EXCH: u16 = 185;
    pub const IMM_ATOMIC_IMAX: u16 = 186;
    pub const IMM_ATOMIC_IMIN: u16 = 187;
    pub const IMM_ATOMIC_UMAX: u16 = 188;
    pub const IMM_ATOMIC_UMIN: u16 = 189;
    pub const SYNC: u16 = 190;
    pub const DADD: u16 = 191;
    pub const DMAX: u16 = 192;
    pub const DMIN: u16 = 193;
    pub const DMUL: u16 = 194;
    pub const DEQ: u16 = 195;
    pub const DGE: u16 = 196;
    pub const DLT: u16 = 197;
    pub const DNE: u16 = 198;
    pub const DMOV: u16 = 199;
    pub const DMOVC: u16 = 200;
    pub const DTOF: u16 = 201;
    pub const FTOD: u16 = 202;
    pub const EVAL_SNAPPED: u16 = 203;
    pub const EVAL_SAMPLE_INDEX: u16 = 204;
    pub const EVAL_CENTROID: u16 = 205;
    pub const DCL_GS_INSTANCE_COUNT: u16 = 206;
    pub const ABORT: u16 = 207;
    pub const DEBUG_BREAK: u16 = 208;
    /// Direct3D 11.1's extended doubles (209 is reserved).
    pub const DDIV: u16 = 210;
    pub const DFMA: u16 = 211;
    pub const DRCP: u16 = 212;
    pub const MSAD: u16 = 213;
    pub const DTOI: u16 = 214;
    pub const DTOU: u16 = 215;
    pub const ITOD: u16 = 216;
    pub const UTOD: u16 = 217;
    /// The highest opcode of shader model 5.0 (with 11.1's).
    pub const LAST: u16 = 217;
}

/// Register files (D3D10_SB_OPERAND_TYPE).
#[allow(dead_code)]
pub mod file {
    pub const TEMP: u8 = 0;
    pub const INPUT: u8 = 1;
    pub const OUTPUT: u8 = 2;
    pub const INDEXABLE_TEMP: u8 = 3;
    pub const IMMEDIATE32: u8 = 4;
    pub const IMMEDIATE64: u8 = 5;
    pub const SAMPLER: u8 = 6;
    pub const RESOURCE: u8 = 7;
    pub const CONSTANT_BUFFER: u8 = 8;
    pub const IMMEDIATE_CONSTANT_BUFFER: u8 = 9;
    pub const LABEL: u8 = 10;
    pub const INPUT_PRIMITIVEID: u8 = 11;
    pub const STREAM: u8 = 16;
    pub const FUNCTION_BODY: u8 = 17;
    pub const FUNCTION_TABLE: u8 = 18;
    pub const INTERFACE: u8 = 19;
    /// A class instance's data (this[slot]): constant buffer, offset in
    /// it, first texture and first sampler.
    pub const THIS_POINTER: u8 = 29;
    pub const OUTPUT_DEPTH: u8 = 12;
    pub const NULL: u8 = 13;
    pub const OUTPUT_COVERAGE_MASK: u8 = 15;
    pub const OUTPUT_CONTROL_POINT_ID: u8 = 22;
    pub const INPUT_FORK_INSTANCE_ID: u8 = 23;
    pub const INPUT_JOIN_INSTANCE_ID: u8 = 24;
    pub const INPUT_CONTROL_POINT: u8 = 25;
    pub const OUTPUT_CONTROL_POINT: u8 = 26;
    pub const INPUT_PATCH_CONSTANT: u8 = 27;
    pub const INPUT_DOMAIN_POINT: u8 = 28;
    pub const UNORDERED_ACCESS_VIEW: u8 = 30;
    pub const THREAD_GROUP_SHARED_MEMORY: u8 = 31;
    pub const INPUT_THREAD_ID: u8 = 32;
    pub const INPUT_THREAD_GROUP_ID: u8 = 33;
    pub const INPUT_THREAD_ID_IN_GROUP: u8 = 34;
    pub const INPUT_COVERAGE_MASK: u8 = 35;
    pub const INPUT_THREAD_ID_IN_GROUP_FLATTENED: u8 = 36;
    pub const INPUT_GS_INSTANCE_ID: u8 = 37;
    pub const OUTPUT_DEPTH_GREATER_EQUAL: u8 = 38;
    pub const OUTPUT_DEPTH_LESS_EQUAL: u8 = 39;
}

/// A register a relative index is read from (`r0.x` in `cb0[r0.x + 4]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Relative {
    pub file: u8,
    pub index: [u32; 2],
    pub component: u8,
}

/// One operand, resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Operand {
    pub file: u8,
    /// Components written (destinations).
    pub mask: u8,
    /// Components read, by result component (sources).
    pub swizzle: [u8; 4],
    /// 0 none, 1 negate, 2 absolute value, 3 both.
    pub modifier: u8,
    /// Index dimensions used.
    pub dims: u8,
    pub index: [u32; 3],
    pub relative: [Option<Relative>; 3],
    /// An immediate's value.
    pub value: [u32; 4],
}

/// One instruction.
#[derive(Clone, Copy, Debug)]
pub struct Instruction {
    pub opcode: u16,
    /// _sat: float results clamped to [0, 1].
    pub saturate: bool,
    /// The _nz form of a conditional (else _z).
    pub nonzero: bool,
    /// resinfo's return type: 0 float, 1 rcpFloat, 2 uint.
    pub return_type: u8,
    /// Texel offsets (aoffimmi).
    pub offset: [i8; 3],
    /// Operands: `operands[first..first + count]` of the program.
    pub first: u32,
    pub count: u8,
    /// Where flow goes: see `Program::link`.
    pub target: u32,
}

/// A switch's cases: (value, instruction), the default's instruction and
/// the instruction after its endswitch.
#[derive(Clone, Debug, Default)]
pub struct Switch {
    pub cases: Vec<(u32, u32)>,
    pub default: Option<u32>,
    pub end: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Program {
    pub instructions: Vec<Instruction>,
    pub operands: Vec<Operand>,
    pub switches: Vec<Switch>,
    /// Instruction of each label (l#), by label number.
    pub labels: Vec<u32>,
    pub temp_count: u32,
    /// Size of each indexable temporary (x#).
    pub indexable: Vec<u32>,
    pub input_count: u32,
    pub output_count: u32,
    pub immediate: Vec<[u32; 4]>,
    pub interpolation: Vec<(u32, u32)>,
    pub textures: Vec<u32>,
    pub samplers: Vec<u32>,
    pub writes_depth: bool,
    pub uses_discard: bool,
    /// A pixel shader's `[earlydepthstencil]`: dcl_globalFlags with
    /// forceEarlyDepthStencil (D3D11_SB_GLOBAL_FLAG_FORCE_EARLY_DEPTH_STENCIL,
    /// bit 13 of the token). The depth and stencil tests (and writes) run
    /// before the shader, whatever it does.
    pub early_depth_stencil: bool,
    /// deriv_rt*, or a sample with an implicit level of detail.
    pub uses_derivatives: bool,
    /// A geometry shader's declarations: input primitive, output topology,
    /// most vertices emitted.
    pub input_primitive: u32,
    pub output_topology: u32,
    pub max_output_vertices: u32,
    /// Times a geometry shader runs per primitive (dcl_gsinstances).
    pub gs_instances: u32,
    /// A compute shader's threads per group.
    pub thread_group: [u32; 3],
    /// UAVs (u#), structured buffers (t#) and group-shared memory (g#)
    /// by register: see `Access`.
    pub uavs: Vec<(u32, Access)>,
    pub structured: Vec<(u32, u32)>,
    /// g#: its access and its size in dwords.
    pub shared: Vec<(u32, Access, u32)>,
    /// A hull or domain shader's declarations: control points in and
    /// out, domain (1 isoline, 2 triangle, 3 quad), partitioning (1
    /// integer, 2 pow2, 3 fractional odd, 4 fractional even), output
    /// primitive (1 point, 2 line, 3 triangle cw, 4 triangle ccw), the
    /// largest tessellation factor.
    pub input_control_points: u32,
    pub output_control_points: u32,
    pub domain: u32,
    pub partitioning: u32,
    pub output_primitive: u32,
    pub max_tess_factor: f32,
    /// A hull shader's phases, in order.
    pub phases: Vec<Phase>,
    /// Interfaces (shader model 5's dynamic linkage): each function
    /// body's (fb#) label instruction, each function table's (ft#)
    /// bodies by call site, and the interfaces (fp#) declared.
    pub function_bodies: Vec<u32>,
    pub function_tables: Vec<Vec<u32>>,
    pub interfaces: Vec<Interface>,
}

/// An interface declaration (dcl_interface fp#[array][sites] = {ft...}):
/// its first slot, the slots its array takes, and the function tables a
/// class bound to it may have.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Interface {
    pub slot: u32,
    pub array: u32,
    pub tables: Vec<u32>,
}

/// How a UAV or group-shared memory register is addressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Elements of a format, by texel coordinates.
    Typed,
    /// Bytes.
    Raw,
    /// Structures of this many bytes: (index, byte in the structure).
    Structured(u32),
}

/// A hull shader phase: its kind (`op::HS_CONTROL_POINT_PHASE`,
/// `HS_FORK_PHASE` or `HS_JOIN_PHASE`), its first instruction, and how
/// many times it runs (a fork or join phase's instance count).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Phase {
    pub kind: u16,
    pub start: u32,
    pub instances: u32,
}

struct Cursor<'a> {
    tokens: &'a [u32],
    at: usize,
}

impl Cursor<'_> {
    fn next(&mut self) -> Result<u32, String> {
        let token = *self.tokens.get(self.at).ok_or("DXBC: operand runs past its instruction")?;
        self.at += 1;
        Ok(token)
    }
}

fn operand(cursor: &mut Cursor) -> Result<Operand, String> {
    let token = cursor.next()?;
    let components = token & 3;
    let mut result = Operand {
        file: ((token >> 12) & 0xFF) as u8,
        mask: 0xF,
        swizzle: [0, 1, 2, 3],
        modifier: 0,
        dims: ((token >> 20) & 3) as u8,
        index: [0; 3],
        relative: [None; 3],
        value: [0; 4],
    };
    match components {
        0 => result.mask = 0,
        1 => {
            result.mask = 1;
            result.swizzle = [0; 4];
        }
        2 => match (token >> 2) & 3 {
            0 => result.mask = ((token >> 4) & 0xF) as u8,
            1 => {
                result.swizzle = core::array::from_fn(|i| ((token >> (4 + 2 * i)) & 3) as u8);
            }
            _ => {
                let c = ((token >> 4) & 3) as u8;
                result.swizzle = [c; 4];
            }
        },
        _ => return Err("DXBC: operands of N components are not supported".into()),
    }
    let mut extended = token & 0x8000_0000 != 0;
    while extended {
        let ext = cursor.next()?;
        if ext & 0x3F == 1 {
            result.modifier = ((ext >> 6) & 0xFF) as u8;
        }
        extended = ext & 0x8000_0000 != 0;
    }
    match result.file {
        file::IMMEDIATE32 => {
            if components == 2 {
                for i in 0..4 {
                    result.value[i] = cursor.next()?;
                }
            } else {
                result.value = [cursor.next()?; 4];
            }
        }
        // Doubles, low dword first: d(a, b) fills .xy and .zw, d(a) both.
        file::IMMEDIATE64 => {
            if components == 2 {
                for i in 0..4 {
                    result.value[i] = cursor.next()?;
                }
            } else {
                let (low, high) = (cursor.next()?, cursor.next()?);
                result.value = [low, high, low, high];
                result.swizzle = [0, 1, 2, 3];
            }
        }
        _ => {}
    }
    for dim in 0..result.dims as usize {
        let representation = (token >> (22 + 3 * dim)) & 7;
        match representation {
            0 => result.index[dim] = cursor.next()?,
            1 => {
                // 64-bit: high dword first.
                let _high = cursor.next()?;
                result.index[dim] = cursor.next()?;
            }
            2..=4 => {
                if representation == 3 {
                    result.index[dim] = cursor.next()?;
                } else if representation == 4 {
                    let _high = cursor.next()?;
                    result.index[dim] = cursor.next()?;
                }
                let inner = operand(cursor)?;
                if inner.relative.iter().any(Option::is_some) {
                    return Err("DXBC: nested relative addressing".into());
                }
                result.relative[dim] =
                    Some(Relative { file: inner.file, index: [inner.index[0], inner.index[1]], component: inner.swizzle[0] });
            }
            other => return Err(format!("DXBC: index representation {other}")),
        }
    }
    Ok(result)
}

/// Whether the interpreter runs an opcode.
pub fn executable(opcode: u16) -> bool {
    matches!(
        opcode,
        0..=87
            | op::LOD
            | op::GATHER4
            | op::SAMPLE_INFO
            | op::BUFINFO
            | op::EMIT_STREAM..=op::INTERFACE_CALL
            | op::DERIV_RTX_COARSE..=op::SWAPC
            | op::LD_UAV_TYPED..=op::FTOD
            | op::EVAL_SNAPPED..=op::EVAL_CENTROID
            | op::DDIV..=op::UTOD
    )
}

/// The register an operand names, for declarations.
/// D3D11's limits on what a shader declares.
mod limits {
    /// Temporary registers, r# and x# together.
    pub const TEMPS: usize = 4096;
    /// Input and output registers of a stage.
    pub const IO: u32 = 32;
    /// Group shared memory: 32 KiB.
    pub const SHARED_WORDS: u64 = 32 << 10 >> 2;
    /// Labels, function bodies and function tables.
    pub const LABELS: usize = 1 << 16;
}

fn register(op: &Operand) -> u32 {
    op.index[op.dims.saturating_sub(1) as usize]
}

impl Program {
    pub fn decode(tokens: &[u32]) -> Result<Program, String> {
        let mut program = Program::default();
        let mut at = 0;
        while at < tokens.len() {
            let token = tokens[at];
            let opcode = (token & 0x7FF) as u16;
            if opcode == op::CUSTOMDATA {
                let length = *tokens.get(at + 1).ok_or("DXBC: truncated custom data")? as usize;
                if length < 2 || at + length > tokens.len() {
                    return Err("DXBC: bad custom data length".into());
                }
                // Class 3: the immediate constant buffer.
                if token >> 11 == 3 {
                    program.immediate =
                        tokens[at + 2..at + length].chunks(4).map(|c| core::array::from_fn(|i| c.get(i).copied().unwrap_or(0))).collect();
                }
                at += length;
                continue;
            }
            if opcode > op::LAST {
                return Err(format!("DXBC: unknown opcode {opcode}"));
            }
            let length = ((token >> 24) & 0x7F) as usize;
            if length == 0 || at + length > tokens.len() {
                return Err(format!("DXBC: bad length {length} of opcode {opcode}"));
            }
            let body = &tokens[at..at + length];
            at += length;
            let mut cursor = Cursor { tokens: body, at: 1 };
            let mut instruction = Instruction {
                opcode,
                saturate: token & (1 << 13) != 0,
                nonzero: token & (1 << 18) != 0,
                return_type: ((token >> 11) & 3) as u8,
                offset: [0; 3],
                first: program.operands.len() as u32,
                count: 0,
                target: 0,
            };
            let mut extended = token & 0x8000_0000 != 0;
            while extended {
                let ext = cursor.next()?;
                if ext & 0x3F == 1 {
                    let signed = |shift: u32| (((ext >> shift) & 0xF) as i8) << 4 >> 4;
                    instruction.offset = [signed(9), signed(13), signed(17)];
                }
                extended = ext & 0x8000_0000 != 0;
            }
            if program.declaration(opcode, token, &mut cursor)? {
                continue;
            }
            // What is not run is kept, for an error when reached, without
            // its operands.
            if executable(opcode) {
                if opcode == op::INTERFACE_CALL {
                    // fcall's call site comes before its operand: kept as
                    // an immediate operand.
                    let site = cursor.next()?;
                    program.operands.push(Operand {
                        file: file::IMMEDIATE32,
                        mask: 1,
                        swizzle: [0; 4],
                        modifier: 0,
                        dims: 0,
                        index: [0; 3],
                        relative: [None; 3],
                        value: [site; 4],
                    });
                    instruction.count += 1;
                }
                {
                    while cursor.at < body.len() {
                        let operand = operand(&mut cursor)?;
                        if matches!(operand.file, file::OUTPUT_DEPTH | file::OUTPUT_DEPTH_GREATER_EQUAL | file::OUTPUT_DEPTH_LESS_EQUAL) {
                            program.writes_depth = true;
                        }
                        program.operands.push(operand);
                        instruction.count += 1;
                    }
                }
            }
            if opcode == op::DISCARD {
                program.uses_discard = true;
            }
            if matches!(
                opcode,
                op::DERIV_RTX | op::DERIV_RTY | op::DERIV_RTX_COARSE..=op::DERIV_RTY_FINE | op::SAMPLE | op::SAMPLE_C | op::SAMPLE_B | op::LOD
            ) {
                program.uses_derivatives = true;
            }
            if opcode == op::LABEL {
                let operand = program.operands.get(instruction.first as usize);
                let label = operand.map_or(0, |o| o.index[0]) as usize;
                // A function body (label fb#) or a subroutine (label l#).
                let list = if operand.is_some_and(|o| o.file == file::FUNCTION_BODY) { &mut program.function_bodies } else { &mut program.labels };
                if label >= limits::LABELS {
                    return Err(format!("DXBC: label {label}"));
                }
                if list.len() <= label {
                    list.resize(label + 1, u32::MAX);
                }
                list[label] = program.instructions.len() as u32;
            }
            program.instructions.push(instruction);
            if matches!(opcode, op::HS_CONTROL_POINT_PHASE..=op::HS_JOIN_PHASE) {
                program.phases.push(Phase { kind: opcode, start: program.instructions.len() as u32, instances: 1 });
            }
        }
        program.link()?;
        program.validate()?;
        Ok(program)
    }

    /// What D3D11 allows a shader to declare. Its numbers are raw tokens:
    /// a shader of 40 bytes asked for 64 GiB of temps (#351).
    fn validate(&self) -> Result<(), String> {
        let temps = self.indexable.iter().fold(self.temp_count as u64, |n, &size| n + size as u64);
        if temps > limits::TEMPS as u64 {
            return Err(format!("DXBC: {temps} temporary registers"));
        }
        if self.input_count > limits::IO || self.output_count > limits::IO {
            return Err(format!("DXBC: {} inputs, {} outputs", self.input_count, self.output_count));
        }
        let shared = self.shared.iter().fold(0u64, |n, s| n + s.2 as u64);
        if shared > limits::SHARED_WORDS {
            return Err(format!("DXBC: {shared} words of group shared memory"));
        }
        let [x, y, z] = self.thread_group;
        if x > 1024 || y > 1024 || z > 64 || x as u64 * y as u64 * z as u64 > 1024 {
            return Err(format!("DXBC: thread group {x} x {y} x {z}"));
        }
        if self.max_output_vertices > 1024 || self.gs_instances > 32 {
            return Err(format!("DXBC: {} vertices, {} instances", self.max_output_vertices, self.gs_instances));
        }
        Ok(())
    }

    /// A declaration: noted, and true (it is no instruction).
    fn declaration(&mut self, opcode: u16, token: u32, cursor: &mut Cursor) -> Result<bool, String> {
        match opcode {
            // Each hull shader phase declares its own.
            op::DCL_TEMPS => self.temp_count = self.temp_count.max(cursor.next()?),
            op::DCL_INDEXABLE_TEMP => {
                let (index, size) = (cursor.next()? as usize, cursor.next()?);
                if index >= limits::TEMPS {
                    return Err(format!("DXBC: indexable temp x{index}"));
                }
                if self.indexable.len() <= index {
                    self.indexable.resize(index + 1, 0);
                }
                self.indexable[index] = size;
            }
            op::DCL_INPUT | op::DCL_INPUT_SGV | op::DCL_INPUT_SIV | op::DCL_INPUT_PS | op::DCL_INPUT_PS_SGV | op::DCL_INPUT_PS_SIV => {
                let operand = operand(cursor)?;
                if operand.file == file::INPUT {
                    let reg = register(&operand);
                    self.input_count = self.input_count.max(reg + 1);
                    if matches!(opcode, op::DCL_INPUT_PS | op::DCL_INPUT_PS_SGV | op::DCL_INPUT_PS_SIV) {
                        self.interpolation.push((reg, (token >> 11) & 0xF));
                    }
                }
            }
            op::DCL_OUTPUT | op::DCL_OUTPUT_SGV | op::DCL_OUTPUT_SIV => {
                let operand = operand(cursor)?;
                match operand.file {
                    file::OUTPUT => self.output_count = self.output_count.max(register(&operand) + 1),
                    file::OUTPUT_DEPTH | file::OUTPUT_DEPTH_GREATER_EQUAL | file::OUTPUT_DEPTH_LESS_EQUAL => self.writes_depth = true,
                    _ => {}
                }
            }
            op::DCL_RESOURCE => {
                let operand = operand(cursor)?;
                self.textures.push(register(&operand));
            }
            op::DCL_SAMPLER => {
                let operand = operand(cursor)?;
                self.samplers.push(register(&operand));
            }
            op::DCL_GS_INPUT_PRIMITIVE => self.input_primitive = (token >> 11) & 0x3F,
            op::DCL_GS_OUTPUT_PRIMITIVE_TOPOLOGY => self.output_topology = (token >> 11) & 0x7F,
            op::DCL_MAX_OUTPUT_VERTEX_COUNT => self.max_output_vertices = cursor.next()?,
            op::DCL_GS_INSTANCE_COUNT => self.gs_instances = cursor.next()?,
            op::DCL_THREAD_GROUP => self.thread_group = [cursor.next()?, cursor.next()?, cursor.next()?],
            op::DCL_UAV_TYPED | op::DCL_UAV_RAW | op::DCL_UAV_STRUCTURED => {
                let reg = register(&operand(cursor)?);
                let access = match opcode {
                    op::DCL_UAV_TYPED => Access::Typed,
                    op::DCL_UAV_RAW => Access::Raw,
                    _ => Access::Structured(cursor.next()?),
                };
                self.uavs.push((reg, access));
            }
            op::DCL_TGSM_RAW => {
                let reg = register(&operand(cursor)?);
                let bytes = cursor.next()?;
                self.shared.push((reg, Access::Raw, bytes.div_ceil(4)));
            }
            op::DCL_TGSM_STRUCTURED => {
                let reg = register(&operand(cursor)?);
                let (stride, count) = (cursor.next()?, cursor.next()?);
                self.shared.push((reg, Access::Structured(stride), (stride.saturating_mul(count)).div_ceil(4)));
            }
            op::DCL_RESOURCE_RAW => {
                let reg = register(&operand(cursor)?);
                self.textures.push(reg);
                self.structured.push((reg, 0));
            }
            op::DCL_RESOURCE_STRUCTURED => {
                let reg = register(&operand(cursor)?);
                self.textures.push(reg);
                self.structured.push((reg, cursor.next()?));
            }
            op::DCL_INPUT_CONTROL_POINT_COUNT => self.input_control_points = (token >> 11) & 0x3F,
            op::DCL_OUTPUT_CONTROL_POINT_COUNT => self.output_control_points = (token >> 11) & 0x3F,
            op::DCL_TESS_DOMAIN => self.domain = (token >> 11) & 3,
            op::DCL_TESS_PARTITIONING => self.partitioning = (token >> 11) & 7,
            op::DCL_TESS_OUTPUT_PRIMITIVE => self.output_primitive = (token >> 11) & 7,
            op::DCL_HS_MAX_TESSFACTOR => self.max_tess_factor = f32::from_bits(cursor.next()?),
            op::DCL_HS_FORK_PHASE_INSTANCE_COUNT | op::DCL_HS_JOIN_PHASE_INSTANCE_COUNT => {
                let count = cursor.next()?;
                if let Some(phase) = self.phases.last_mut() {
                    phase.instances = count;
                }
            }
            // The bodies are found by their labels.
            op::DCL_FUNCTION_BODY => {}
            op::DCL_FUNCTION_TABLE => {
                let (table, count) = (cursor.next()? as usize, cursor.next()?);
                if table >= limits::LABELS {
                    return Err(format!("DXBC: function table ft{table}"));
                }
                let bodies = (0..count).map(|_| cursor.next()).collect::<Result<Vec<u32>, String>>()?;
                if self.function_tables.len() <= table {
                    self.function_tables.resize(table + 1, Vec::new());
                }
                self.function_tables[table] = bodies;
            }
            op::DCL_INTERFACE => {
                let (slot, _sites, counts) = (cursor.next()?, cursor.next()?, cursor.next()?);
                let tables = (0..counts & 0xFFFF).map(|_| cursor.next()).collect::<Result<Vec<u32>, String>>()?;
                self.interfaces.push(Interface { slot, array: (counts >> 16).max(1), tables });
            }
            op::DCL_GLOBAL_FLAGS => self.early_depth_stencil = token & (1 << 13) != 0,
            op::DCL_CONSTANT_BUFFER | 91 | 107 | 112 | op::DCL_STREAM => {}
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Find where flow goes. `target` is, for if: the instruction after
    /// its else (or its endif); else: its endif; loop: the instruction
    /// after its endloop; endloop: the instruction after its loop; break(c):
    /// the instruction after the endloop or endswitch it leaves;
    /// continue(c): its loop's endloop; switch: its entry in `switches`.
    pub(crate) fn link(&mut self) -> Result<(), String> {
        enum Open {
            If { at: usize, otherwise: Option<usize> },
            Loop { at: usize, breaks: Vec<usize>, continues: Vec<usize> },
            Switch { at: usize, table: Switch, breaks: Vec<usize> },
        }
        let mut open: Vec<Open> = Vec::new();
        for index in 0..self.instructions.len() {
            match self.instructions[index].opcode {
                op::IF => open.push(Open::If { at: index, otherwise: None }),
                op::ELSE => match open.last_mut() {
                    Some(Open::If { at, otherwise }) if otherwise.is_none() => {
                        self.instructions[*at].target = index as u32 + 1;
                        *otherwise = Some(index);
                    }
                    _ => return Err("DXBC: else without if".into()),
                },
                op::ENDIF => match open.pop() {
                    Some(Open::If { at, otherwise }) => match otherwise {
                        Some(e) => self.instructions[e].target = index as u32,
                        None => self.instructions[at].target = index as u32,
                    },
                    _ => return Err("DXBC: endif without if".into()),
                },
                op::LOOP => open.push(Open::Loop { at: index, breaks: Vec::new(), continues: Vec::new() }),
                op::ENDLOOP => match open.pop() {
                    Some(Open::Loop { at, breaks, continues }) => {
                        self.instructions[index].target = at as u32 + 1;
                        self.instructions[at].target = index as u32 + 1;
                        for b in breaks {
                            self.instructions[b].target = index as u32 + 1;
                        }
                        for c in continues {
                            self.instructions[c].target = index as u32;
                        }
                    }
                    _ => return Err("DXBC: endloop without loop".into()),
                },
                op::SWITCH => open.push(Open::Switch { at: index, table: Switch::default(), breaks: Vec::new() }),
                op::CASE => {
                    let value = self.operands.get(self.instructions[index].first as usize).map_or(0, |o| o.value[0]);
                    match open.last_mut() {
                        Some(Open::Switch { table, .. }) => table.cases.push((value, index as u32)),
                        _ => return Err("DXBC: case outside a switch".into()),
                    }
                }
                op::DEFAULT => match open.last_mut() {
                    Some(Open::Switch { table, .. }) => table.default = Some(index as u32),
                    _ => return Err("DXBC: default outside a switch".into()),
                },
                op::ENDSWITCH => match open.pop() {
                    Some(Open::Switch { at, mut table, breaks }) => {
                        table.end = index as u32 + 1;
                        for b in breaks {
                            self.instructions[b].target = index as u32 + 1;
                        }
                        self.instructions[at].target = self.switches.len() as u32;
                        self.switches.push(table);
                    }
                    _ => return Err("DXBC: endswitch without switch".into()),
                },
                op::BREAK | op::BREAKC => {
                    match open.iter_mut().rev().find(|o| !matches!(o, Open::If { .. })) {
                        Some(Open::Loop { breaks, .. }) | Some(Open::Switch { breaks, .. }) => breaks.push(index),
                        _ => return Err("DXBC: break outside a loop or switch".into()),
                    }
                }
                op::CONTINUE | op::CONTINUEC => match open.iter_mut().rev().find(|o| matches!(o, Open::Loop { .. })) {
                    Some(Open::Loop { continues, .. }) => continues.push(index),
                    _ => return Err("DXBC: continue outside a loop".into()),
                },
                // A subroutine's body starts: what is open ends with the
                // program before it.
                op::LABEL => open.clear(),
                _ => {}
            }
        }
        Ok(())
    }
}
