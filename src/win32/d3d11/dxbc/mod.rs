//! Direct3D shader bytecode (DXBC, shader models 4.0, 4.1 and 5.0): the
//! container, its signatures, and an interpreter for the program.
//!
//! A program is decoded once ([`Shader::parse`]) into instructions with
//! their operands resolved (register file, indices, swizzle, modifiers) and
//! their jump targets found, then run per vertex or per pixel by
//! [`execute`] over an [`Invocation`] that keeps its registers between
//! runs, so running allocates nothing.
//!
//! Executed: the vertex, geometry and pixel stages' float, integer, bit,
//! conversion and flow instructions, subroutines, texture sampling and
//! loads through [`Bindings`], the immediate constant buffer, indexable
//! temporaries and relative addressing; a geometry shader's per-vertex
//! inputs (`v[vertex][register]`), emits and cuts. Decoded but not run
//! (execute returns an error when one is reached): doubles, UAVs and
//! atomics, gather, hull/domain phases and interfaces.
//!
//! Screen-space derivatives (`deriv_rt*`, and the level of detail of
//! `sample`, `sample_b`, `sample_c`) come from neighbouring pixels the
//! caller runs the same program for first (see [`Invocation::record_derivatives`]):
//! each derivative point of such a run is recorded, and the pixel's own
//! run differences its values with them, in the order they come.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod affine;
mod decode;
mod exec;
#[cfg(test)]
mod tests;

pub use exec::execute;
/// The decoded form, for front ends that build programs themselves (the
/// GLSL compiler of `opengl::glsl`).
pub(crate) use decode::{file, op, Instruction, Operand, Program, Relative};

/// The pipeline stage a program is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Pixel,
    Vertex,
    Geometry,
    Hull,
    Domain,
    Compute,
}

/// One element of an input or output signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignatureElement {
    pub name: String,
    pub semantic_index: u32,
    /// D3D_NAME: 0 none (or SV_Target in an output, see `name`), 1
    /// SV_Position, 6 SV_VertexID, 8 SV_InstanceID, 9 SV_IsFrontFace, ...
    pub system_value: u32,
    /// D3D_REGISTER_COMPONENT_TYPE: 1 uint, 2 sint, 3 float.
    pub component_type: u32,
    pub register: u32,
    pub mask: u8,
    /// Components the program reads (inputs) or does not always write
    /// (outputs: the bits are inverted, as Windows stores them).
    pub used_mask: u8,
}

/// A decoded shader.
#[derive(Clone, Debug)]
pub struct Shader {
    pub stage: Stage,
    pub version: (u8, u8),
    pub inputs: Vec<SignatureElement>,
    pub outputs: Vec<SignatureElement>,
    pub(crate) program: decode::Program,
}

impl Shader {
    /// A shader from a program built in its decoded form (by another front
    /// end than DXBC: OpenGL's GLSL), with its flow linked. Registers are
    /// sized by the program's counts; there are no signatures.
    pub(crate) fn assemble(stage: Stage, mut program: Program) -> Result<Shader, String> {
        program.link()?;
        Ok(Shader { stage, version: (4, 0), inputs: Vec::new(), outputs: Vec::new(), program })
    }

    /// Decode a DXBC container: its signatures (ISGN/ISG1, OSGN/OSG5/OSG1)
    /// and program (SHDR/SHEX). The checksum is not verified.
    pub fn parse(bytes: &[u8]) -> Result<Shader, String> {
        let chunks = container(bytes)?;
        let mut inputs = Vec::new();
        let mut outputs = Vec::new();
        let mut program = None;
        for (tag, data) in chunks {
            match &tag {
                b"ISGN" => inputs = signature(data, 24)?,
                b"ISG1" => inputs = signature(data, 32)?,
                b"OSGN" => outputs = signature(data, 24)?,
                b"OSG5" => outputs = signature(data, 28)?,
                b"OSG1" => outputs = signature(data, 32)?,
                b"SHDR" | b"SHEX" => program = Some(data),
                _ => {}
            }
        }
        let code = program.ok_or("DXBC: no SHDR/SHEX chunk")?;
        let tokens: Vec<u32> = code.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        let version = *tokens.first().ok_or("DXBC: empty program")?;
        let stage = match version >> 16 {
            0 => Stage::Pixel,
            1 => Stage::Vertex,
            2 => Stage::Geometry,
            3 => Stage::Hull,
            4 => Stage::Domain,
            5 => Stage::Compute,
            other => return Err(format!("DXBC: unknown program type {other}")),
        };
        let length = (*tokens.get(1).ok_or("DXBC: no program length")? as usize).min(tokens.len());
        let program = decode::Program::decode(&tokens[2.min(length)..length])?;
        Ok(Shader { stage, version: (((version >> 4) & 0xF) as u8, (version & 0xF) as u8), inputs, outputs, program })
    }

    /// Whether the program writes a depth (oDepth, or the SM5
    /// conservative oDepthGE/oDepthLE).
    pub fn writes_depth(&self) -> bool {
        self.program.writes_depth
    }

    /// Whether the program can discard its pixel.
    pub fn uses_discard(&self) -> bool {
        self.program.uses_discard
    }

    /// Whether the program takes screen-space derivatives (deriv_rt*, or
    /// a sample with an implicit level of detail).
    pub fn uses_derivatives(&self) -> bool {
        self.program.uses_derivatives
    }

    /// A geometry shader's input primitive (D3D10_SB_PRIMITIVE: 1 point,
    /// 2 line, 3 triangle, 6 line with adjacency, 7 triangle with
    /// adjacency); 0 for other stages.
    pub fn input_primitive(&self) -> u32 {
        self.program.input_primitive
    }

    /// The vertices a geometry shader reads per primitive.
    pub fn input_vertices(&self) -> usize {
        match self.program.input_primitive {
            2 => 2,
            3 => 3,
            6 => 4,
            7 => 6,
            _ => 1,
        }
    }

    /// A geometry shader's output topology (D3D10_SB_PRIMITIVE_TOPOLOGY:
    /// 1 point list, 3 line strip, 5 triangle strip).
    pub fn output_topology(&self) -> u32 {
        self.program.output_topology
    }

    /// The most vertices a geometry shader emits per run.
    pub fn max_output_vertices(&self) -> u32 {
        self.program.max_output_vertices
    }

    /// How a pixel shader's input register is interpolated (D3D10_SB_
    /// INTERPOLATION_MODE: 1 constant, 2 linear, 3 linear centroid, 4
    /// linear without perspective, 5 the same centroid, 6 linear sample, 7
    /// the same without perspective); 0 when undeclared.
    pub fn interpolation(&self, register: u32) -> u32 {
        self.program.interpolation.iter().find(|(r, _)| *r == register).map_or(0, |(_, mode)| *mode)
    }

    /// The texture slots (t#) and sampler slots (s#) the program declares.
    pub fn resources(&self) -> (&[u32], &[u32]) {
        (&self.program.textures, &self.program.samplers)
    }
}

/// How a sample picks its mip level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lod {
    /// From the coordinate's screen-space derivatives (sample, sample_b,
    /// sample_c, sample_d), plus a bias (sample_b).
    Gradient { ddx: [f32; 4], ddy: [f32; 4], bias: f32 },
    /// The level given (sample_l, sample_c_lz).
    Level(f32),
}

/// What a running shader reads from outside: constant buffers, textures
/// and samplers.
pub trait Bindings {
    /// cb<slot>[index] as raw bits (out of range: zeros).
    fn constant(&self, slot: u32, index: u32) -> [u32; 4];
    /// sample/sample_l/sample_b/sample_c(_lz)/sample_d: t<texture>,
    /// s<sampler>, the level picked by `lod`; `compare` is the reference
    /// value of the _c forms.
    fn sample(&self, texture: u32, sampler: u32, coord: [f32; 4], lod: Lod, compare: Option<f32>, offset: [i32; 3]) -> [f32; 4];
    /// ld and ld_ms: integer texel coordinates (and the mip level in .w for
    /// a texture that is not a buffer); the four components' raw bits after
    /// format conversion (floats and UNORM as f32 bits, UINT/SINT as
    /// integers).
    fn load(&self, texture: u32, coord: [i32; 4], offset: [i32; 3]) -> [u32; 4];
    /// resinfo: width, height, depth or array size and the number of mip
    /// levels, as floats.
    fn resinfo(&self, texture: u32, mip: u32) -> [f32; 4];
}

/// One run of a shader: its input and output registers, and the registers
/// it works in (kept between runs, so reusing an invocation allocates
/// nothing).
#[derive(Clone, Debug)]
pub struct Invocation {
    /// v# by register index: the caller fills them from the input
    /// signature, system values included (SV_VertexID, SV_InstanceID,
    /// SV_Position, SV_IsFrontFace as ~0 or 0, ...).
    pub inputs: Vec<[u32; 4]>,
    /// o# by register index (zeroed when a run starts).
    pub outputs: Vec<[u32; 4]>,
    /// oDepth, when the program wrote it.
    pub depth: Option<f32>,
    /// The pixel was discarded.
    pub discarded: bool,
    /// SV_PrimitiveID as the geometry stage reads it (vPrim).
    pub primitive_id: u32,
    /// A geometry shader's input registers per vertex: `v[n][r]` is
    /// `inputs[n * vertex_stride + r]`.
    pub vertex_stride: usize,
    /// What a geometry shader emitted: each vertex's output registers, a
    /// strip ending at None (cut).
    pub emitted: Vec<Option<Vec<[u32; 4]>>>,
    pub(crate) derivatives: Derivatives,
    pub(crate) temps: Vec<[u32; 4]>,
    pub(crate) indexable: Vec<Vec<[u32; 4]>>,
    pub(crate) calls: Vec<usize>,
}

impl Invocation {
    /// Registers sized for `shader`'s signatures and declarations.
    pub fn new(shader: &Shader) -> Self {
        let p = &shader.program;
        let registers = |elements: &[SignatureElement], declared: u32| {
            elements.iter().map(|e| e.register + 1).max().unwrap_or(0).max(declared) as usize
        };
        let stride = registers(&shader.inputs, p.input_count);
        let vertices = if shader.stage == Stage::Geometry { shader.input_vertices() } else { 1 };
        Invocation {
            inputs: vec![[0; 4]; stride * vertices],
            outputs: vec![[0; 4]; registers(&shader.outputs, p.output_count)],
            depth: None,
            discarded: false,
            primitive_id: 0,
            vertex_stride: stride,
            emitted: Vec::new(),
            derivatives: Derivatives::Off,
            temps: vec![[0; 4]; p.temp_count as usize],
            indexable: p.indexable.iter().map(|&size| vec![[0; 4]; size as usize]).collect(),
            calls: Vec::with_capacity(8),
        }
    }
}

/// Where a run's screen-space derivatives come from.
#[derive(Clone, Debug, Default)]
pub(crate) enum Derivatives {
    /// None: every derivative is 0.
    #[default]
    Off,
    /// A neighbour's run: each derivative point's value, in order.
    Record(Vec<[f32; 4]>),
    /// The pixel's own run: its horizontal and vertical neighbours'
    /// values, and whether each neighbour is right/below (1) or
    /// left/above (-1) of it.
    Use { x: Vec<[f32; 4]>, y: Vec<[f32; 4]>, signs: [f32; 2], at: usize },
}

impl Derivatives {
    /// The derivatives (d/dx, d/dy) of `value` at the next derivative
    /// point.
    pub(crate) fn at(&mut self, value: [f32; 4]) -> ([f32; 4], [f32; 4]) {
        match self {
            Derivatives::Off => ([0.0; 4], [0.0; 4]),
            Derivatives::Record(values) => {
                values.push(value);
                ([0.0; 4], [0.0; 4])
            }
            Derivatives::Use { x, y, signs, at } => {
                let n = *at;
                *at += 1;
                let nx = x.get(n).copied().unwrap_or(value);
                let ny = y.get(n).copied().unwrap_or(value);
                let d = |other: [f32; 4], sign: f32| core::array::from_fn(|i| (other[i] - value[i]) * sign);
                (d(nx, signs[0]), d(ny, signs[1]))
            }
        }
    }
}

impl Invocation {
    /// The next run is a neighbour's: its derivative points are recorded
    /// (and its own derivatives are 0).
    pub fn record_derivatives(&mut self) {
        self.derivatives = Derivatives::Record(Vec::new());
    }

    /// What a neighbour's run recorded.
    pub fn take_recorded(&mut self) -> Vec<[f32; 4]> {
        match core::mem::take(&mut self.derivatives) {
            Derivatives::Record(values) => values,
            _ => Vec::new(),
        }
    }

    /// The next run differences its derivative points with the horizontal
    /// neighbour's (`x`, at +1 or -1 pixels: `signs[0]`) and the vertical
    /// one's.
    pub fn use_derivatives(&mut self, x: Vec<[f32; 4]>, y: Vec<[f32; 4]>, signs: [f32; 2]) {
        self.derivatives = Derivatives::Use { x, y, signs, at: 0 };
    }

    /// Derivatives are 0 (a pixel run alone, or another stage).
    pub fn no_derivatives(&mut self) {
        self.derivatives = Derivatives::Off;
    }
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, String> {
    bytes
        .get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| format!("DXBC: truncated at {at}"))
}

/// The chunks of a DXBC container: (four-character tag, data).
fn container(bytes: &[u8]) -> Result<Vec<([u8; 4], &[u8])>, String> {
    if bytes.get(..4) != Some(b"DXBC") {
        return Err("not a DXBC container".into());
    }
    let total = (u32_at(bytes, 24)? as usize).min(bytes.len());
    let count = u32_at(bytes, 28)? as usize;
    let mut chunks = Vec::with_capacity(count.min(64));
    for index in 0..count.min(64) {
        let offset = u32_at(bytes, 32 + index * 4)? as usize;
        let tag: [u8; 4] = bytes.get(offset..offset + 4).ok_or("DXBC: chunk out of range")?.try_into().unwrap_or([0; 4]);
        let size = u32_at(bytes, offset + 4)? as usize;
        let data = bytes.get(offset + 8..offset + 8 + size).filter(|_| offset + 8 + size <= total).ok_or("DXBC: chunk out of range")?;
        chunks.push((tag, data));
    }
    Ok(chunks)
}

/// A signature chunk with elements of `stride` bytes: 24 (ISGN, OSGN),
/// 28 (OSG5: a stream first) or 32 (ISG1, OSG1: a stream first and a
/// minimum precision last).
fn signature(data: &[u8], stride: usize) -> Result<Vec<SignatureElement>, String> {
    let count = u32_at(data, 0)? as usize;
    let first = u32_at(data, 4)? as usize;
    let skip = if stride == 24 { 0 } else { 4 };
    let mut elements = Vec::with_capacity(count.min(64));
    for index in 0..count {
        let at = first + index * stride + skip;
        let name_at = u32_at(data, at)? as usize;
        let name: Vec<u8> = data.get(name_at..).unwrap_or(&[]).iter().take_while(|&&b| b != 0).copied().collect();
        let masks = data.get(at + 20..at + 22).ok_or("DXBC: truncated signature")?;
        elements.push(SignatureElement {
            name: String::from_utf8_lossy(&name).into_owned(),
            semantic_index: u32_at(data, at + 4)?,
            system_value: u32_at(data, at + 8)?,
            component_type: u32_at(data, at + 12)?,
            register: u32_at(data, at + 16)?,
            mask: masks[0],
            used_mask: masks[1],
        });
    }
    Ok(elements)
}
