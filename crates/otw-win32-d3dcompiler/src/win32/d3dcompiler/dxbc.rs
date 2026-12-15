//! Writing DXBC: program tokens (the inverse of `d3d11::dxbc`'s decoder),
//! declarations, signature chunks and the container with its checksum.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use otw_shader::dxbc::{file, op, Instruction, Operand};

/// One element of a signature to write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
    pub name: String,
    pub index: u32,
    /// D3D_NAME (0 none, 1 position, 6 vertex id, 8 instance id, 9 is
    /// front face, 64 target, 65 depth).
    pub system_value: u32,
    /// D3D_REGISTER_COMPONENT_TYPE: 1 uint, 2 sint, 3 float.
    pub component_type: u32,
    pub register: u32,
    pub mask: u8,
    /// Inputs: components read; outputs: components never written
    /// (Windows stores the inverse).
    pub rw_mask: u8,
}

/// A signature chunk (ISGN, OSGN: 24-byte elements).
pub fn signature(elements: &[Element]) -> Vec<u8> {
    signature_of(elements, None)
}

/// An OSG5 chunk: a geometry shader's outputs, each with its stream
/// (28-byte elements, the stream first).
pub fn signature5(elements: &[Element], streams: &[u32]) -> Vec<u8> {
    signature_of(elements, Some(streams))
}

fn signature_of(elements: &[Element], streams: Option<&[u32]>) -> Vec<u8> {
    let stride = if streams.is_some() { 28 } else { 24 };
    let mut out = Vec::new();
    push32(&mut out, elements.len() as u32);
    push32(&mut out, 8);
    let mut names: Vec<u8> = Vec::new();
    let names_at = 8 + stride * elements.len();
    let mut offsets = Vec::new();
    for e in elements {
        // Elements with one name share its string.
        let existing = elements.iter().position(|o| o.name == e.name).filter(|&i| i < offsets.len());
        let at = match existing {
            Some(i) => offsets[i],
            None => {
                let at = names_at + names.len();
                names.extend_from_slice(e.name.as_bytes());
                names.push(0);
                while names.len() % 4 != 0 {
                    names.push(0xAB);
                }
                at
            }
        };
        offsets.push(at);
    }
    for (k, (e, at)) in elements.iter().zip(&offsets).enumerate() {
        if let Some(streams) = streams {
            push32(&mut out, streams.get(k).copied().unwrap_or(0));
        }
        push32(&mut out, *at as u32);
        push32(&mut out, e.index);
        push32(&mut out, e.system_value);
        push32(&mut out, e.component_type);
        push32(&mut out, e.register);
        out.extend_from_slice(&[e.mask, e.rw_mask, 0, 0]);
    }
    out.extend_from_slice(&names);
    out
}

fn push32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// A container of `chunks`, with its checksum.
pub fn container(chunks: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let header = 32 + 4 * chunks.len();
    let mut out = Vec::new();
    out.extend_from_slice(b"DXBC");
    out.extend_from_slice(&[0; 16]);
    push32(&mut out, 1);
    push32(&mut out, 0);
    push32(&mut out, chunks.len() as u32);
    let mut at = header;
    for (_, data) in chunks {
        push32(&mut out, at as u32);
        at += 8 + data.len().next_multiple_of(4);
    }
    for (tag, data) in chunks {
        out.extend_from_slice(tag);
        push32(&mut out, data.len().next_multiple_of(4) as u32);
        out.extend_from_slice(data);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    let total = out.len() as u32;
    out[24..28].copy_from_slice(&total.to_le_bytes());
    let sum = checksum(&out);
    for (i, word) in sum.iter().enumerate() {
        out[4 + 4 * i..8 + 4 * i].copy_from_slice(&word.to_le_bytes());
    }
    out
}

/// The container's checksum: MD5 over everything after it, with the
/// length placed as Direct3D places it (its own padding, not MD5's).
pub fn checksum(dxbc: &[u8]) -> [u32; 4] {
    let data = dxbc.get(20..).unwrap_or(&[]);
    let bits = (data.len() as u32).wrapping_mul(8);
    let mut state = [0x6745_2301u32, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476];
    let full = data.len() / 64 * 64;
    for block in data[..full].chunks_exact(64) {
        md5_block(&mut state, block);
    }
    let left = &data[full..];
    let mut block = [0u8; 64];
    if left.len() >= 56 {
        block[..left.len()].copy_from_slice(left);
        block[left.len()] = 0x80;
        md5_block(&mut state, &block);
        block = [0; 64];
        block[..4].copy_from_slice(&bits.to_le_bytes());
        block[60..].copy_from_slice(&((bits >> 2) | 1).to_le_bytes());
        md5_block(&mut state, &block);
    } else {
        block[..4].copy_from_slice(&bits.to_le_bytes());
        block[4..4 + left.len()].copy_from_slice(left);
        block[4 + left.len()] = 0x80;
        block[60..].copy_from_slice(&((bits >> 2) | 1).to_le_bytes());
        md5_block(&mut state, &block);
    }
    state
}

fn md5_block(state: &mut [u32; 4], block: &[u8]) {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 4, 11, 16,
        23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let m: [u32; 16] = core::array::from_fn(|i| u32::from_le_bytes([block[4 * i], block[4 * i + 1], block[4 * i + 2], block[4 * i + 3]]));
    let [mut a, mut b, mut c, mut d] = *state;
    for i in 0..64 {
        let k = ((i as f64 + 1.0).sin().abs() * 4_294_967_296.0) as u32;
        let (f, g) = match i / 16 {
            0 => ((b & c) | (!b & d), i),
            1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
            2 => (b ^ c ^ d, (3 * i + 5) % 16),
            _ => (c ^ (b | !d), (7 * i) % 16),
        };
        let rotated = a.wrapping_add(f).wrapping_add(k).wrapping_add(m[g]).rotate_left(S[i]);
        a = d;
        d = c;
        c = b;
        b = b.wrapping_add(rotated);
    }
    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
}

/// Program tokens being written.
#[derive(Default)]
pub struct Writer {
    pub tokens: Vec<u32>,
}

/// The operand tokens of `o` (its own token, extensions, immediates,
/// indices).
pub fn operand_tokens(o: &Operand, source: bool) -> Vec<u32> {
    let mut out = Vec::new();
    let mut token = (u32::from(o.file) << 12) | (u32::from(o.dims) << 20);
    let components = match o.file {
        file::SAMPLER | file::RESOURCE | file::LABEL | file::NULL if o.mask == 0 => 0,
        file::NULL => 0,
        file::OUTPUT_DEPTH
        | file::OUTPUT_DEPTH_GREATER_EQUAL
        | file::OUTPUT_DEPTH_LESS_EQUAL
        | file::INPUT_PRIMITIVEID
        | file::OUTPUT_CONTROL_POINT_ID
        | file::INPUT_FORK_INSTANCE_ID
        | file::INPUT_JOIN_INSTANCE_ID => 1,
        file::IMMEDIATE32 if !source => 1,
        _ if o.mask == 0 && !source => 0,
        _ => 2,
    };
    token |= components;
    if components == 2 {
        if source {
            token |= 1 << 2;
            for (i, s) in o.swizzle.iter().enumerate() {
                token |= u32::from(s & 3) << (4 + 2 * i);
            }
        } else {
            token |= u32::from(o.mask & 0xF) << 4;
        }
    }
    for dim in 0..o.dims as usize {
        let representation = match (o.relative[dim], o.index[dim]) {
            (None, _) => 0,
            (Some(_), 0) => 2,
            (Some(_), _) => 3,
        };
        token |= representation << (22 + 3 * dim);
    }
    let modifier = source && o.modifier != 0;
    if modifier {
        token |= 1 << 31;
    }
    out.push(token);
    if modifier {
        out.push(1 | (u32::from(o.modifier) << 6));
    }
    if o.file == file::IMMEDIATE32 {
        if components == 2 {
            out.extend_from_slice(&o.value);
        } else {
            out.push(o.value[0]);
        }
    }
    for dim in 0..o.dims as usize {
        match o.relative[dim] {
            None => out.push(o.index[dim]),
            Some(r) => {
                if o.index[dim] != 0 {
                    out.push(o.index[dim]);
                }
                let dims = if r.file == file::CONSTANT_BUFFER || r.file == file::INDEXABLE_TEMP { 2 } else { 1 };
                let inner = (2 << 2) | 2 | (u32::from(r.component & 3) << 4) | (u32::from(r.file) << 12) | (dims << 20);
                out.push(inner);
                out.push(r.index[0]);
                if dims == 2 {
                    out.push(r.index[1]);
                }
            }
        }
    }
    out
}

/// Whether an instruction's first `n` operands are destinations.
pub(super) fn destinations(opcode: u16) -> usize {
    match opcode {
        op::BREAKC | op::CALLC | op::CONTINUEC | op::IF | op::RETC | op::DISCARD | op::SWITCH | op::CASE | op::CALL | op::LABEL => 0,
        op::SINCOS | op::UDIV | op::IMUL | op::UMUL | op::UADDC | op::USUBB | op::SWAPC => 2,
        // The result, then the UAV or group-shared memory changed.
        op::IMM_ATOMIC_ALLOC..=op::IMM_ATOMIC_UMIN => 2,
        op::BREAK | op::CONTINUE | op::ELSE | op::ENDIF | op::ENDLOOP | op::ENDSWITCH | op::LOOP | op::RET | op::DEFAULT | op::NOP
        | op::EMIT | op::CUT | op::EMITTHENCUT => 0,
        _ => 1,
    }
}

impl Writer {
    fn opcode(&mut self, token: u32, body: &[u32]) {
        self.tokens.push(token | (((body.len() + 1) as u32) << 24));
        self.tokens.extend_from_slice(body);
    }

    /// An instruction with its operands.
    pub fn instruction(&mut self, i: &Instruction, operands: &[Operand]) {
        let mut token = u32::from(i.opcode);
        if i.saturate {
            token |= 1 << 13;
        }
        if i.nonzero {
            token |= 1 << 18;
        }
        if i.opcode == op::RESINFO {
            token |= u32::from(i.return_type & 3) << 11;
        }
        if i.opcode == op::SYNC {
            // Threads in group (1), group-shared memory (2), UAVs in the
            // group (4) or everywhere (8).
            token |= u32::from(i.return_type & 0xF) << 11;
        }
        let mut body = Vec::new();
        if i.offset != [0; 3] {
            token |= 1 << 31;
            let o = |v: i8| (v as u32) & 0xF;
            body.push(1 | (o(i.offset[0]) << 9) | (o(i.offset[1]) << 13) | (o(i.offset[2]) << 17));
        }
        let dsts = destinations(i.opcode);
        for (n, operand) in operands.iter().enumerate() {
            body.extend(operand_tokens(operand, n >= dsts));
        }
        self.opcode(token, &body);
    }

    pub fn global_flags(&mut self, flags: u32) {
        self.opcode(u32::from(op::DCL_GLOBAL_FLAGS) | (flags << 11), &[]);
    }

    pub fn temps(&mut self, count: u32) {
        if count > 0 {
            self.opcode(u32::from(op::DCL_TEMPS), &[count]);
        }
    }

    pub fn indexable_temp(&mut self, index: u32, size: u32) {
        self.opcode(u32::from(op::DCL_INDEXABLE_TEMP), &[index, size, 4]);
    }

    /// cb<slot>[size]; dynamically indexed or not.
    pub fn constant_buffer(&mut self, slot: u32, size: u32, dynamic: bool) {
        let token = u32::from(op::DCL_CONSTANT_BUFFER) | (u32::from(dynamic) << 11);
        let body = operand_tokens(&reg(file::CONSTANT_BUFFER, 2, [slot, size, 0], 0xF), true);
        self.opcode(token, &body);
    }

    /// s<slot>, comparison or default mode.
    pub fn sampler(&mut self, slot: u32, comparison: bool) {
        let token = u32::from(op::DCL_SAMPLER) | (u32::from(comparison) << 11);
        let body = operand_tokens(&reg(file::SAMPLER, 1, [slot, 0, 0], 0), false);
        self.opcode(token, &body);
    }

    /// t<slot> of a resource dimension (D3D10_SB_RESOURCE_DIMENSION: 1
    /// buffer, 2 1D, 3 2D, 4 2D MS, 5 3D, 6 cube, 7 1D array, 8 2D array,
    /// 9 2D MS array, 10 cube array) returning `ret` (D3D10_SB_RESOURCE_
    /// RETURN_TYPE: 1 unorm, 2 snorm, 3 sint, 4 uint, 5 float) per
    /// component.
    pub fn resource(&mut self, slot: u32, dimension: u32, ret: u32) {
        let token = u32::from(op::DCL_RESOURCE) | (dimension << 11);
        let mut body = operand_tokens(&reg(file::RESOURCE, 1, [slot, 0, 0], 0), false);
        body.push(ret | (ret << 4) | (ret << 8) | (ret << 12));
        self.opcode(token, &body);
    }

    /// t<slot> as a structured (`stride` bytes) or raw (0) buffer.
    pub fn resource_buffer(&mut self, slot: u32, stride: u32) {
        let mut body = operand_tokens(&reg(file::RESOURCE, 1, [slot, 0, 0], 0), false);
        if stride == 0 {
            self.opcode(u32::from(op::DCL_RESOURCE_RAW), &body);
        } else {
            body.push(stride);
            self.opcode(u32::from(op::DCL_RESOURCE_STRUCTURED), &body);
        }
    }

    /// u<slot>, typed (a resource dimension and return type, as
    /// `resource`).
    pub fn uav_typed(&mut self, slot: u32, dimension: u32, ret: u32) {
        let mut body = operand_tokens(&reg(file::UNORDERED_ACCESS_VIEW, 1, [slot, 0, 0], 0), false);
        body.push(ret | (ret << 4) | (ret << 8) | (ret << 12));
        self.opcode(u32::from(op::DCL_UAV_TYPED) | (dimension << 11), &body);
    }

    /// u<slot> of structures of `stride` bytes, with a hidden counter or
    /// not (append and consume buffers).
    pub fn uav_structured(&mut self, slot: u32, stride: u32, counter: bool) {
        let mut body = operand_tokens(&reg(file::UNORDERED_ACCESS_VIEW, 1, [slot, 0, 0], 0), false);
        body.push(stride);
        self.opcode(u32::from(op::DCL_UAV_STRUCTURED) | (u32::from(counter) << 23), &body);
    }

    pub fn uav_raw(&mut self, slot: u32) {
        let body = operand_tokens(&reg(file::UNORDERED_ACCESS_VIEW, 1, [slot, 0, 0], 0), false);
        self.opcode(u32::from(op::DCL_UAV_RAW), &body);
    }

    /// g<index>: `count` structures of `stride` bytes.
    pub fn shared_structured(&mut self, index: u32, stride: u32, count: u32) {
        let mut body = operand_tokens(&reg(file::THREAD_GROUP_SHARED_MEMORY, 1, [index, 0, 0], 0), false);
        body.push(stride);
        body.push(count);
        self.opcode(u32::from(op::DCL_TGSM_STRUCTURED), &body);
    }

    pub fn thread_group(&mut self, size: [u32; 3]) {
        self.opcode(u32::from(op::DCL_THREAD_GROUP), &size);
    }

    /// dcl_input of a system value register (vThreadID, vPrim, ...).
    pub fn input_special(&mut self, f: u8, mask: u8) {
        let o = operand_tokens(&reg(f, 0, [0; 3], mask), false);
        self.opcode(u32::from(op::DCL_INPUT), &o);
    }

    /// dcl_input v[vertices][r].mask (geometry shaders).
    pub fn input_gs(&mut self, vertices: u32, r: u32, mask: u8) {
        let o = operand_tokens(&reg(file::INPUT, 2, [vertices, r, 0], mask), false);
        self.opcode(u32::from(op::DCL_INPUT), &o);
    }

    /// dcl_input of a patch's control points: v[n][r], vicp[n][r] or
    /// vocp[n][r].
    pub fn input_points(&mut self, f: u8, points: u32, r: u32, mask: u8) {
        let o = operand_tokens(&reg(f, 2, [points, r, 0], mask), false);
        self.opcode(u32::from(op::DCL_INPUT), &o);
    }

    /// dcl_input vpc<r>.mask, or dcl_input_siv with a tessellation
    /// factor's name (D3D10_SB_NAME).
    pub fn input_patch(&mut self, r: u32, mask: u8, name: Option<u32>) {
        let mut body = operand_tokens(&reg(file::INPUT_PATCH_CONSTANT, 1, [r, 0, 0], mask), false);
        match name {
            None => self.opcode(u32::from(op::DCL_INPUT), &body),
            Some(name) => {
                body.push(name);
                self.opcode(u32::from(op::DCL_INPUT_SIV), &body);
            }
        }
    }

    /// dcl_hs_fork_phase_instance_count (or the join phase's).
    pub fn phase_instances(&mut self, join: bool, count: u32) {
        let opcode = if join { op::DCL_HS_JOIN_PHASE_INSTANCE_COUNT } else { op::DCL_HS_FORK_PHASE_INSTANCE_COUNT };
        self.opcode(u32::from(opcode), &[count]);
    }

    /// dcl_indexrange: `count` registers of file `f` from `first`, with
    /// components `mask`, indexed at run time.
    pub fn index_range(&mut self, f: u8, first: u32, mask: u8, count: u32) {
        let mut body = operand_tokens(&reg(f, 1, [first, 0, 0], mask), false);
        body.push(count);
        self.opcode(91, &body);
    }

    /// hs_decls, hs_control_point_phase, hs_fork_phase, hs_join_phase.
    pub fn phase(&mut self, opcode: u16) {
        self.opcode(u32::from(opcode), &[]);
    }

    /// A hull or domain shader's declaration with its value in the
    /// opcode token: control point counts, domain, partitioning, output
    /// primitive.
    pub fn tess_declaration(&mut self, opcode: u16, value: u32) {
        self.opcode(u32::from(opcode) | (value << 11), &[]);
    }

    pub fn max_tess_factor(&mut self, factor: f32) {
        self.opcode(u32::from(op::DCL_HS_MAX_TESSFACTOR), &[factor.to_bits()]);
    }

    /// A geometry shader's input primitive (D3D10_SB_PRIMITIVE).
    pub fn gs_input_primitive(&mut self, primitive: u32) {
        self.opcode(u32::from(op::DCL_GS_INPUT_PRIMITIVE) | (primitive << 11), &[]);
    }

    /// A geometry shader's output topology (D3D10_SB_PRIMITIVE_TOPOLOGY).
    pub fn gs_output_topology(&mut self, topology: u32) {
        self.opcode(u32::from(op::DCL_GS_OUTPUT_PRIMITIVE_TOPOLOGY) | (topology << 11), &[]);
    }

    pub fn gs_max_vertices(&mut self, count: u32) {
        self.opcode(u32::from(op::DCL_MAX_OUTPUT_VERTEX_COUNT), &[count]);
    }

    pub fn gs_instances(&mut self, count: u32) {
        self.opcode(u32::from(op::DCL_GS_INSTANCE_COUNT), &[count]);
    }

    /// dcl_stream m<stream>.
    pub fn stream(&mut self, stream: u32) {
        let o = operand_tokens(&reg(file::STREAM, 1, [stream, 0, 0], 0), false);
        self.opcode(u32::from(op::DCL_STREAM), &o);
    }

    /// dcl_input v<r>.mask (vertex shaders), or with a system value.
    pub fn input(&mut self, r: u32, mask: u8, system_value: Option<u32>) {
        let o = operand_tokens(&reg(file::INPUT, 1, [r, 0, 0], mask), false);
        match system_value {
            None => self.opcode(u32::from(op::DCL_INPUT), &o),
            Some(name) => {
                let mut body = o;
                body.push(name);
                self.opcode(u32::from(op::DCL_INPUT_SGV), &body);
            }
        }
    }

    /// A pixel shader's input with its interpolation (D3D10_SB_
    /// INTERPOLATION_MODE) and system value.
    pub fn input_ps(&mut self, r: u32, mask: u8, interpolation: u32, system_value: Option<u32>) {
        let mut body = operand_tokens(&reg(file::INPUT, 1, [r, 0, 0], mask), false);
        let opcode = match system_value {
            None => op::DCL_INPUT_PS,
            Some(name) => {
                body.push(name);
                // Position: interpolated (siv); the rest: sgv.
                if name == 1 {
                    op::DCL_INPUT_PS_SIV
                } else {
                    op::DCL_INPUT_PS_SGV
                }
            }
        };
        self.opcode(u32::from(opcode) | (interpolation << 11), &body);
    }

    pub fn output(&mut self, r: u32, mask: u8, system_value: Option<u32>) {
        let mut body = operand_tokens(&reg(file::OUTPUT, 1, [r, 0, 0], mask), false);
        match system_value {
            None => self.opcode(u32::from(op::DCL_OUTPUT), &body),
            Some(name) => {
                body.push(name);
                self.opcode(u32::from(op::DCL_OUTPUT_SIV), &body);
            }
        }
    }

    pub fn output_depth(&mut self) {
        let body = operand_tokens(&reg(file::OUTPUT_DEPTH, 0, [0; 3], 1), false);
        self.opcode(u32::from(op::DCL_OUTPUT), &body);
    }

    /// The immediate constant buffer.
    pub fn immediate(&mut self, values: &[[u32; 4]]) {
        if values.is_empty() {
            return;
        }
        self.tokens.push(u32::from(op::CUSTOMDATA) | (3 << 11));
        self.tokens.push(2 + 4 * values.len() as u32);
        for v in values {
            self.tokens.extend_from_slice(v);
        }
    }

    /// The program chunk (SHDR, or SHEX from model 5) of a stage
    /// (D3D10_SB_TOKENIZED_PROGRAM_TYPE: 0 pixel, 1 vertex, 2 geometry).
    pub fn program(&self, stage: u32, major: u32, minor: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + 4 * self.tokens.len());
        push32(&mut out, (stage << 16) | (major << 4) | minor);
        push32(&mut out, 2 + self.tokens.len() as u32);
        for t in &self.tokens {
            push32(&mut out, *t);
        }
        out
    }
}

/// A register operand.
pub fn reg(f: u8, dims: u8, index: [u32; 3], mask: u8) -> Operand {
    Operand { file: f, mask, swizzle: [0, 1, 2, 3], modifier: 0, dims, index, relative: [None; 3], value: [0; 4] }
}
