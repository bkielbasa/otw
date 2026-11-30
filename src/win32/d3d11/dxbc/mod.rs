//! Direct3D shader bytecode (DXBC, shader models 4.0, 4.1 and 5.0): the
//! container, its signatures, and an interpreter for the program.
//!
//! A program is decoded once ([`Shader::parse`]) into instructions with
//! their operands resolved (register file, indices, swizzle, modifiers) and
//! their jump targets found, then run per vertex or per pixel by
//! [`execute`] over an [`Invocation`] that keeps its registers between
//! runs, so running allocates nothing.
//!
//! Executed: the vertex and pixel stages' float, integer, bit, conversion
//! and flow instructions, subroutines, texture sampling and loads through
//! [`Bindings`], the immediate constant buffer, indexable temporaries and
//! relative addressing. Decoded but not run (execute returns an error when
//! one is reached): doubles, UAVs and atomics, gather, geometry-shader
//! emits, hull/domain phases and interfaces. Screen-space derivatives are
//! 0 (each pixel runs alone).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

mod decode;
mod exec;
#[cfg(test)]
mod tests;

pub use exec::execute;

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

/// What a running shader reads from outside: constant buffers, textures
/// and samplers.
pub trait Bindings {
    /// cb<slot>[index] as raw bits (out of range: zeros).
    fn constant(&self, slot: u32, index: u32) -> [u32; 4];
    /// sample/sample_l/sample_b/sample_c(_lz)/sample_d: t<texture>,
    /// s<sampler>. `lod` None is implicit (the caller picks level 0);
    /// `compare` is the reference value of the _c forms.
    #[allow(clippy::too_many_arguments)]
    fn sample(&self, texture: u32, sampler: u32, coord: [f32; 4], lod: Option<f32>, bias: f32, compare: Option<f32>, offset: [i32; 3]) -> [f32; 4];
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
        Invocation {
            inputs: vec![[0; 4]; registers(&shader.inputs, p.input_count)],
            outputs: vec![[0; 4]; registers(&shader.outputs, p.output_count)],
            depth: None,
            discarded: false,
            temps: vec![[0; 4]; p.temp_count as usize],
            indexable: p.indexable.iter().map(|&size| vec![[0; 4]; size as usize]).collect(),
            calls: Vec::with_capacity(8),
        }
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
