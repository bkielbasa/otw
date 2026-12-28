//! Direct3D shader bytecode (DXBC, shader models 4.0, 4.1 and 5.0): the
//! container, its signatures, and an interpreter for the program.
//!
//! A program is decoded once ([`Shader::parse`]) into instructions with
//! their operands resolved (register file, indices, swizzle, modifiers) and
//! their jump targets found, then run per vertex or per pixel by
//! [`execute`] over an [`Invocation`] that keeps its registers between
//! runs, so running allocates nothing.
//!
//! Executed: every stage's float, integer, bit, conversion and flow
//! instructions, subroutines, texture sampling and loads through
//! [`Bindings`], the immediate constant buffer, indexable temporaries and
//! relative addressing; a geometry shader's per-vertex inputs
//! (`v[vertex][register]`), emits and cuts on any of its four streams and
//! its instances; a hull shader's phases (the caller runs each from its
//! [`Phase`]: the control point phase per output point, the fork and join
//! phases per instance) and a domain shader's control points, patch
//! constants and domain location; a compute shader's thread IDs, typed,
//! raw and structured UAVs and group-shared memory, atomics and the
//! append/consume counters, and its barriers (`sync` with threads in the
//! group: [`resume`] returns [`Run::Barrier`] and the caller runs the
//! group's other threads to it before resuming); gather (gather4 and its
//! _c, _po and _po_c forms, through [`Bindings::gather`]); doubles (two
//! per register: .xy and .zw, low dword first), Direct3D 11.1's extended
//! ones and msad; interfaces (`fcall` through the function table the
//! class instance bound to the slot has, [`Bindings::interface`], and
//! `this[]`). Decoded but not run (execute returns an error when one is
//! reached): sample_pos, abort and debug_break.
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
mod helper;
mod quad;
#[cfg(test)]
mod tests;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

pub use decode::{Access, Phase};
pub use exec::{execute, execute_helper, resume, Run, STEP_LIMIT};
pub use quad::{execute_quad, execute_straight, wide, Lanes4, Quad, Straight};
/// The decoded form, for front ends that build programs themselves (the
/// GLSL compiler of `opengl::glsl`).
pub use decode::{file, op, Instruction, Operand, Program, Relative};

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
    /// The geometry shader output stream (OSG5, OSG1; 0 otherwise).
    pub stream: u32,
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
    /// A hull shader's patch constant outputs, a domain shader's inputs
    /// (PCSG, PSG1).
    pub patch: Vec<SignatureElement>,
    /// The classes and interface slots of a program with interfaces
    /// (IFCE).
    pub classes: Classes,
    pub program: decode::Program,
    /// A pixel shader's helper program, for the runs that only record its
    /// derivative points (see `helper`).
    pub helper: Option<decode::Program>,
    /// A pixel shader that runs a 2x2 quad at a time (see `quad`), or an
    /// assembled vertex shader that runs four vertices at a time.
    pub quad: bool,
    /// Its arithmetic planned for those runs (see `quad::plan`).
    plan: quad::Plan,
}

/// A program's classes (the IFCE chunk): the class types, the class
/// instances it declares (for ID3D11ClassLinkage::GetClassInstance) and
/// its interface slots.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Classes {
    /// Class types: name and ID.
    pub types: Vec<(String, u32)>,
    pub instances: Vec<ClassInstance>,
    pub slots: Vec<InterfaceSlot>,
}

/// A class instance a program declares: its name, type ID, and where its
/// data is (constant buffer, offset in it in registers, first texture
/// and sampler).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClassInstance {
    pub name: String,
    pub type_id: u32,
    pub data: [u32; 4],
}

/// Interface slots `first..first + span`, and for each class type a
/// class bound to them may have, the function table it uses.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InterfaceSlot {
    pub first: u32,
    pub span: u32,
    pub tables: Vec<(u32, u32)>,
}

impl Classes {
    /// The function table a class of type `type_name` uses in interface
    /// slot `slot`.
    pub fn table(&self, slot: u32, type_name: &str) -> Option<u32> {
        let id = self.types.iter().find(|(name, _)| name == type_name)?.1;
        let s = self.slots.iter().find(|s| (s.first..s.first + s.span).contains(&slot))?;
        s.tables.iter().find(|(t, _)| *t == id).map(|(_, table)| *table)
    }

    /// The IFCE chunk: counts of instances, types, slot records and
    /// slots, then where the type records (instance records follow them)
    /// and the slot records are.
    fn parse(data: &[u8]) -> Result<Classes, String> {
        let u16_at = |at: usize| -> Result<u32, String> {
            data.get(at..at + 2).map(|b| u32::from(u16::from_le_bytes([b[0], b[1]]))).ok_or_else(|| "DXBC: truncated IFCE".to_string())
        };
        let name_at = |at: usize| -> String {
            String::from_utf8_lossy(&data.get(at..).unwrap_or(&[]).iter().take_while(|&&c| c != 0).copied().collect::<Vec<u8>>()).into_owned()
        };
        let (instances, types, records) = (u32_at(data, 0)? as usize, u32_at(data, 4)? as usize, u32_at(data, 8)? as usize);
        let (type_at, slot_at) = (u32_at(data, 20)? as usize, u32_at(data, 24)? as usize);
        let mut classes = Classes::default();
        // A type's ID is its place in the list (the record's own field
        // is taken for that by the disassemblers too).
        for i in 0..types.min(1024) {
            classes.types.push((name_at(u32_at(data, type_at + i * 12)? as usize), i as u32));
        }
        let instance_at = type_at + types * 12;
        for i in 0..instances.min(1024) {
            let at = instance_at + i * 16;
            classes.instances.push(ClassInstance {
                name: name_at(u32_at(data, at)? as usize),
                type_id: u16_at(at + 4)?,
                data: [u16_at(at + 8)?, u16_at(at + 10)?, u16_at(at + 12)?, u16_at(at + 14)?],
            });
        }
        let mut first = 0;
        for i in 0..records.min(1024) {
            let at = slot_at + i * 16;
            let (span, count) = (u32_at(data, at)?, u32_at(data, at + 4)? as usize);
            let (ids, tables) = (u32_at(data, at + 8)? as usize, u32_at(data, at + 12)? as usize);
            let tables = (0..count.min(1024)).map(|k| Ok((u16_at(ids + 2 * k)?, u32_at(data, tables + 4 * k)?))).collect::<Result<_, String>>()?;
            classes.slots.push(InterfaceSlot { first, span, tables });
            first += span;
        }
        Ok(classes)
    }
}

impl Shader {
    /// A shader from a program built in its decoded form (by another front
    /// end than DXBC: OpenGL's GLSL), with its flow linked. Registers are
    /// sized by the program's counts; there are no signatures.
    pub fn assemble(stage: Stage, mut program: Program) -> Result<Shader, String> {
        program.link()?;
        let helper = if stage == Stage::Pixel { helper::helper(&program) } else { None };
        // (A vertex shader's four lanes are four vertices, #2202.)
        let quad = matches!(stage, Stage::Pixel | Stage::Vertex) && quad::supported(&program);
        let plan = if quad { quad::Plan::of(&program) } else { quad::Plan::default() };
        Ok(Shader { stage, version: (4, 0), inputs: Vec::new(), outputs: Vec::new(), patch: Vec::new(), classes: Classes::default(), program, helper, quad, plan })
    }

    /// Decode a DXBC container: its signatures (ISGN/ISG1, OSGN/OSG5/OSG1)
    /// and program (SHDR/SHEX). The checksum is not verified.
    pub fn parse(bytes: &[u8]) -> Result<Shader, String> {
        let chunks = container(bytes)?;
        let mut inputs = Vec::new();
        let mut outputs = Vec::new();
        let mut patch = Vec::new();
        let mut classes = Classes::default();
        let mut program = None;
        for (tag, data) in chunks {
            match &tag {
                b"ISGN" => inputs = signature(data, 24)?,
                b"ISG1" => inputs = signature(data, 32)?,
                b"OSGN" => outputs = signature(data, 24)?,
                b"OSG5" => outputs = signature(data, 28)?,
                b"OSG1" => outputs = signature(data, 32)?,
                b"PCSG" => patch = signature(data, 24)?,
                b"PSG1" => patch = signature(data, 32)?,
                b"IFCE" => classes = Classes::parse(data)?,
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
        let helper = if stage == Stage::Pixel { helper::helper(&program) } else { None };
        let quad = stage == Stage::Pixel && quad::supported(&program);
        let plan = if quad { quad::Plan::of(&program) } else { quad::Plan::default() };
        Ok(Shader { stage, version: (((version >> 4) & 0xF) as u8, (version & 0xF) as u8), inputs, outputs, patch, classes, program, helper, quad, plan })
    }

    /// The decoded program's declarations (thread group, UAVs, the
    /// tessellator's, a hull shader's phases).
    pub fn program(&self) -> &Program {
        &self.program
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

    /// Whether a pixel shader declares `[earlydepthstencil]`
    /// (forceEarlyDepthStencil in dcl_globalFlags).
    pub fn forces_early_depth(&self) -> bool {
        self.program.early_depth_stencil
    }

    /// Whether the program declares a UAV (u#): it may have effects
    /// outside its outputs.
    pub fn has_uavs(&self) -> bool {
        !self.program.uavs.is_empty()
    }

    /// Whether a pixel shader's depth and stencil tests run before it
    /// (D3D11's rule): always with `[earlydepthstencil]`; otherwise only
    /// when running it first could make no difference, that is when it
    /// writes no depth, never discards and has no UAVs (a UAV write or
    /// atomic happens even for a pixel that then fails the test).
    pub fn early_depth(&self) -> bool {
        self.forces_early_depth() || (!self.writes_depth() && !self.uses_discard() && !self.has_uavs())
    }

    /// Whether the program takes screen-space derivatives (deriv_rt*, or
    /// a sample with an implicit level of detail).
    pub fn uses_derivatives(&self) -> bool {
        self.program.uses_derivatives
    }

    /// Whether a pixel shader runs a 2x2 quad at a time ([`execute_quad`]);
    /// otherwise a pixel at a time ([`execute`], with helper runs for
    /// derivatives).
    pub fn runs_quads(&self) -> bool {
        self.quad
    }

    /// How many of its instructions a quad's run takes from its plan
    /// (see `quad::plan`).
    pub fn planned_instructions(&self) -> usize {
        self.plan.planned()
    }

    /// How many of the planned copies its plan leaves out (their readers
    /// read what they copied; see `quad::plan`).
    pub fn copies_left_out(&self) -> usize {
        self.plan.left_out()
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
    /// `sample` for the first `n` of many pixels, their coordinates and
    /// texels by component, no level of detail known (gradients of 0).
    fn sample_wide(&self, texture: u32, sampler: u32, coord: &[[f32; wide::WIDE]; 4], offset: [i32; 3], n: usize, out: &mut [[f32; wide::WIDE]; 4]) {
        wide::sample_each(self, texture, sampler, coord, offset, n, out);
    }
    /// ld and ld_ms: integer texel coordinates (and the mip level in .w for
    /// a texture that is not a buffer); the four components' raw bits after
    /// format conversion (floats and UNORM as f32 bits, UINT/SINT as
    /// integers).
    fn load(&self, texture: u32, coord: [i32; 4], offset: [i32; 3]) -> [u32; 4];
    /// resinfo: width, height, depth or array size and the number of mip
    /// levels, as floats.
    fn resinfo(&self, texture: u32, mip: u32) -> [f32; 4];

    /// ld_uav_typed: a typed UAV's element at integer coordinates (as
    /// `load` converts it); zeros out of range.
    fn uav_load(&self, _uav: u32, _coord: [u32; 4]) -> [u32; 4] {
        [0; 4]
    }
    /// store_uav_typed: write an element (converted to the UAV's format).
    fn uav_store(&self, _uav: u32, _coord: [u32; 4], _value: [u32; 4]) {}
    /// A dword of a raw or structured buffer at a byte offset: of UAV
    /// u<slot> (`uav`) or of shader resource t<slot>; 0 out of range.
    fn word(&self, _uav: bool, _slot: u32, _byte: u32) -> u32 {
        0
    }
    /// Write a dword of a raw or structured UAV.
    fn set_word(&self, _uav: u32, _byte: u32, _value: u32) {}
    /// imm_atomic_alloc (`up`) and imm_atomic_consume: a UAV's hidden
    /// counter, its value before (alloc) or after (consume).
    fn counter(&self, _uav: u32, _up: bool) -> u32 {
        0
    }
    /// resinfo/bufinfo of a UAV: as `resinfo`.
    fn uav_info(&self, _uav: u32, _mip: u32) -> [f32; 4] {
        [0.0; 4]
    }
    /// gather4 and its _c, _po and _po_c forms: component `channel` (0
    /// red to 3 alpha) of the 2x2 texels a bilinear sample at `coord`
    /// reads, on the view's first level, in the order (u0, v1), (u1,
    /// v1), (u1, v0), (u0, v0); for the _c forms each texel's red
    /// compared with `compare` instead (1 passed, 0 failed).
    fn gather(&self, _texture: u32, _sampler: u32, _coord: [f32; 4], _channel: u32, _compare: Option<f32>, _offset: [i32; 3]) -> [f32; 4] {
        [0.0; 4]
    }
    /// Interface slot `slot`'s class instance (shader model 5's dynamic
    /// linkage): the function table its class has there, and its data as
    /// `this[slot]` reads it: constant buffer, offset in it (registers),
    /// first texture and first sampler. Nothing bound: no table
    /// (u32::MAX: its calls do nothing), zeros.
    fn interface(&self, _slot: u32) -> (u32, [u32; 4]) {
        (u32::MAX, [0; 4])
    }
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
    /// strip ending at None (cut); `streams` has each one's stream.
    pub emitted: Vec<Option<Vec<[u32; 4]>>>,
    pub streams: Vec<u32>,
    /// vGSInstanceID, vForkInstanceID or vJoinInstanceID.
    pub instance: u32,
    /// A hull shader's vOutputControlPointID.
    pub control_point: u32,
    /// The output control points (vocp, `control_point_stride` registers
    /// each) a hull shader's fork and join phases read.
    pub control_points: Vec<[u32; 4]>,
    pub control_point_stride: usize,
    /// A domain shader's patch constants (vpc#) and its domain point
    /// (vDomain).
    pub patch: Vec<[u32; 4]>,
    pub domain: [f32; 3],
    /// Outputs are not zeroed when a run starts (a hull shader's patch
    /// constants, written by phase after phase).
    pub keep_outputs: bool,
    /// A compute shader's thread: vThreadID, vThreadGroupID,
    /// vThreadIDInGroup, vThreadIDInGroupFlattened.
    pub thread: [u32; 3],
    pub group: [u32; 3],
    pub group_thread: [u32; 3],
    pub group_index: u32,
    pub derivatives: Derivatives,
    /// Emptied lists of derivative values, for reuse.
    spare: Vec<Vec<[f32; 4]>>,
    pub temps: Vec<[u32; 4]>,
    pub indexable: Vec<Vec<[u32; 4]>>,
    pub calls: Vec<usize>,
    /// Instructions one run may take before it is taken for a runaway
    /// loop and fails ([`STEP_LIMIT`] unless the caller asks for fewer).
    pub step_limit: u32,
}

impl Invocation {
    /// Registers sized for `shader`'s signatures and declarations.
    pub fn new(shader: &Shader) -> Self {
        let mut invocation = Invocation {
            inputs: Vec::new(),
            outputs: Vec::new(),
            depth: None,
            discarded: false,
            primitive_id: 0,
            vertex_stride: 0,
            emitted: Vec::new(),
            streams: Vec::new(),
            instance: 0,
            control_point: 0,
            control_points: Vec::new(),
            control_point_stride: 0,
            patch: Vec::new(),
            domain: [0.0; 3],
            keep_outputs: false,
            thread: [0; 3],
            group: [0; 3],
            group_thread: [0; 3],
            group_index: 0,
            derivatives: Derivatives::Off,
            spare: Vec::new(),
            temps: Vec::new(),
            indexable: Vec::new(),
            calls: Vec::with_capacity(8),
            step_limit: STEP_LIMIT,
        };
        invocation.reset(shader);
        invocation
    }

    /// Made as `new(shader)` makes one, in the lists this one has: a pixel
    /// stage's band takes an invocation used before, for the same shader
    /// or another, and allocates nothing when they are long enough (#394:
    /// a split draw's bands made theirs anew, 16 bands a draw).
    pub fn reset(&mut self, shader: &Shader) {
        let p = &shader.program;
        let registers = |elements: &[SignatureElement], declared: u32| {
            elements.iter().filter(|e| e.register != u32::MAX).map(|e| e.register + 1).max().unwrap_or(0).max(declared) as usize
        };
        let stride = registers(&shader.inputs, p.input_count);
        let vertices = match shader.stage {
            Stage::Geometry => shader.input_vertices(),
            Stage::Hull | Stage::Domain => p.input_control_points.max(1) as usize,
            _ => 1,
        };
        let patch = registers(&shader.patch, 0);
        // A hull shader's outputs: its control point's, or its patch
        // constants.
        let outputs = registers(&shader.outputs, p.output_count).max(if shader.stage == Stage::Hull { patch } else { 0 });
        let zeroed = |list: &mut Vec<[u32; 4]>, len: usize| {
            list.clear();
            list.resize(len, [0; 4]);
        };
        zeroed(&mut self.inputs, stride * vertices);
        zeroed(&mut self.outputs, outputs);
        zeroed(&mut self.patch, patch);
        zeroed(&mut self.temps, p.temp_count as usize);
        self.indexable.truncate(p.indexable.len());
        while self.indexable.len() < p.indexable.len() {
            self.indexable.push(Vec::new());
        }
        for (list, &size) in self.indexable.iter_mut().zip(&p.indexable) {
            zeroed(list, size as usize);
        }
        self.depth = None;
        self.discarded = false;
        self.primitive_id = 0;
        self.vertex_stride = stride;
        self.emitted.clear();
        self.streams.clear();
        self.instance = 0;
        self.control_point = 0;
        self.control_points.clear();
        self.control_point_stride = 0;
        self.domain = [0.0; 3];
        self.keep_outputs = false;
        self.thread = [0; 3];
        self.group = [0; 3];
        self.group_thread = [0; 3];
        self.group_index = 0;
        self.recycle();
        self.calls.clear();
    }
}

/// Where a run's screen-space derivatives come from.
#[derive(Clone, Debug, Default)]
pub enum Derivatives {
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
    pub fn at(&mut self, value: [f32; 4]) -> ([f32; 4], [f32; 4]) {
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
        self.recycle();
        let values = self.spare.pop().unwrap_or_default();
        self.derivatives = Derivatives::Record(values);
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
        self.recycle();
        self.derivatives = Derivatives::Use { x, y, signs, at: 0 };
    }

    /// Derivatives are 0 (a pixel run alone, or another stage).
    pub fn no_derivatives(&mut self) {
        self.recycle();
        self.derivatives = Derivatives::Off;
    }

    /// The lists the last derivatives used, kept for the next ones (a
    /// pixel's three runs allocate nothing).
    fn recycle(&mut self) {
        let mut keep = |mut v: Vec<[f32; 4]>| {
            if v.capacity() != 0 && self.spare.len() < 4 {
                v.clear();
                self.spare.push(v);
            }
        };
        match core::mem::take(&mut self.derivatives) {
            Derivatives::Off => {}
            Derivatives::Record(v) => keep(v),
            Derivatives::Use { x, y, .. } => {
                keep(x);
                keep(y);
            }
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
pub fn container(bytes: &[u8]) -> Result<Vec<([u8; 4], &[u8])>, String> {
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
        let stream = if skip == 4 { u32_at(data, first + index * stride)? } else { 0 };
        let at = first + index * stride + skip;
        let name_at = u32_at(data, at)? as usize;
        let name: Vec<u8> = data.get(name_at..).unwrap_or(&[]).iter().take_while(|&&b| b != 0).copied().collect();
        let masks = data.get(at + 20..at + 22).ok_or("DXBC: truncated signature")?;
        elements.push(SignatureElement {
            name: String::from_utf8_lossy(&name).into_owned(),
            semantic_index: u32_at(data, at + 4)?,
            system_value: u32_at(data, at + 8)?,
            component_type: u32_at(data, at + 12)?,
            stream,
            register: u32_at(data, at + 16)?,
            mask: masks[0],
            used_mask: masks[1],
        });
    }
    Ok(elements)
}
