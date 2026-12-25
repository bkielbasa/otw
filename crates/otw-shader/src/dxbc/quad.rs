//! Running a pixel shader a 2x2 quad at a time, as hardware does (#293).
//!
//! The four pixels of a quad run in lockstep: each instruction is decoded
//! and dispatched once, then done for the four lanes. Lane `l` is the
//! pixel at (x0 + (l & 1), y0 + (l >> 1)) of the quad at (x0, y0), both
//! even. Screen-space derivatives (`deriv_rt*` and the level of detail of
//! `sample`, `sample_b`, `sample_c`) are differences between lanes, so no
//! pixel needs extra runs for its neighbours.
//!
//! A lane is a *pixel* (its results are wanted) or a *helper* (a quad
//! pixel outside the primitive, or one that failed the early depth test):
//! helpers run only when the program takes derivatives, and write
//! nothing that is seen. Divergent flow keeps an execution mask: `if`,
//! `else`, loops, `break`, `continue`, `switch`, `ret` and `discard` turn
//! lanes off and back on, as on a GPU. A discarded lane goes on running as
//! a helper ("flags the current pixel as terminated, while continuing
//! execution, so that other pixels executing in parallel may obtain
//! derivatives", D3D10's `discard`).
//!
//! Derivatives follow D3D11: `deriv_rtx_fine` is the difference of the
//! lane's row (the same for both pixels in it), `deriv_rtx_coarse` the top
//! row's for all four (`deriv_rty_*` likewise with columns, the left one
//! for coarse). The unqualified `deriv_rtx`/`deriv_rty` of shader model 4
//! and an implicit level of detail may be either: they are fine.
//!
//! UAVs (#322): loads run in every lane that runs; stores and atomics
//! only in the lanes that are pixels and not discarded, one lane after
//! another in lane order. Helper lanes write nothing ("helper pixels ...
//! have no side effects", D3D11), and a helper's `imm_atomic_*` result is
//! undefined: 0 here.
//!
//! Subroutines (`call`, `callc`, `label`: the GLSL compiler makes each
//! user function one, #2054) run with the lanes that called them; a
//! `ret` in one turns its lanes off until the subroutine is done, and
//! all go on after the call. Programs with interfaces, doubles,
//! group-shared memory or other opcodes this does not take (see
//! [`supported`]) run a pixel at a time through `exec` as before.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

mod plan;
pub use plan::Plan;

use super::{
    decode::{file, op, Operand, Program},
    exec::{access, atomic_op, b, bfi, bit_extract, byte_address, dot, f, f16_to_f32, f32_to_f16, float1, float2, int1, int2, saturate, STEP_LIMIT},
    Bindings, Lod, Shader,
};

/// A register in the four lanes: `[lane][component]`.
pub type Lanes = [[u32; 4]; 4];

/// All four lanes.
pub const ALL: u8 = 0xF;

/// A quad's four pixels: their input and output registers and the
/// registers they work in (kept between runs).
#[derive(Clone, Debug)]
pub struct Quad {
    /// v# by register index, per lane: the caller fills them.
    pub inputs: [Vec<[u32; 4]>; 4],
    /// o# by register index, per lane (zeroed when a run starts).
    pub outputs: [Vec<[u32; 4]>; 4],
    /// oDepth, per lane, when the program wrote it.
    pub depth: [Option<f32>; 4],
    /// The lanes whose pixel was discarded (bit per lane).
    pub discarded: u8,
    /// The last run took a derivative with a lane off or discarded (the
    /// value D3D leaves undefined; tests compare only the other runs).
    pub divergent: bool,
    /// d/dy is taken upwards (OpenGL's window y, against the rows of
    /// lanes 0 1 above 2 3): its sign flips.
    pub y_up: bool,
    /// r# by register, each by component then lane (`[component][lane]`,
    /// the other way round from `Lanes`): what the planned steps read and
    /// write a component of the four lanes at a time (#1946). Past the
    /// program's `temp_count` of them, the rest of the plan's bank (the
    /// inputs, constants and immediates its steps read, `Plan`).
    temps: Vec<Lanes>,
    temp_count: usize,
    indexable: Vec<Vec<Lanes>>,
    frames: Vec<Frame>,
    /// Instructions one run may take before it is taken for a runaway
    /// loop and fails ([`STEP_LIMIT`] unless the caller asks for fewer).
    pub step_limit: u32,
    /// Run every instruction as it is decoded, none by the shader's plan
    /// ([`Plan`]): the reference the plan is tested against.
    pub plain: bool,
}

impl Quad {
    /// Registers sized for `shader`'s signatures and declarations.
    pub fn new(shader: &Shader) -> Quad {
        let mut quad = Quad {
            inputs: Default::default(),
            outputs: Default::default(),
            depth: [None; 4],
            discarded: 0,
            divergent: false,
            y_up: false,
            temps: Vec::new(),
            temp_count: 0,
            indexable: Vec::new(),
            frames: Vec::with_capacity(8),
            step_limit: STEP_LIMIT,
            plain: false,
        };
        quad.reset(shader);
        quad
    }

    /// Temporary `r` of the program (not the rest of the plan's bank).
    fn temp(&self, r: u32) -> Option<&Lanes> {
        self.temps[..self.temp_count].get(r as usize)
    }

    /// Made as `new(shader)` makes one, in the lists this one has (a
    /// pixel stage's band reuses one, #394).
    pub fn reset(&mut self, shader: &Shader) {
        let p = &shader.program;
        let registers = |elements: &[super::SignatureElement], declared: u32| {
            elements.iter().filter(|e| e.register != u32::MAX).map(|e| e.register + 1).max().unwrap_or(0).max(declared) as usize
        };
        let (inputs, outputs) = (registers(&shader.inputs, p.input_count), registers(&shader.outputs, p.output_count));
        for lane in &mut self.inputs {
            lane.clear();
            lane.resize(inputs, [0; 4]);
        }
        for lane in &mut self.outputs {
            lane.clear();
            lane.resize(outputs, [0; 4]);
        }
        self.depth = [None; 4];
        self.discarded = 0;
        self.divergent = false;
        self.y_up = false;
        self.temps.clear();
        self.temp_count = p.temp_count as usize;
        self.temps.resize(shader.plan.bank().max(self.temp_count), [[0; 4]; 4]);
        self.indexable.truncate(p.indexable.len());
        while self.indexable.len() < p.indexable.len() {
            self.indexable.push(Vec::new());
        }
        for (list, &size) in self.indexable.iter_mut().zip(&p.indexable) {
            list.clear();
            list.resize(size as usize, [[0; 4]; 4]);
        }
        self.frames.clear();
    }
}

/// Whether a program can run a quad at a time: only opcodes and register
/// files this module does.
pub fn supported(program: &Program) -> bool {
    let opcode_ok = |o: u16| {
        matches!(
            o,
            op::ADD | op::MUL | op::DIV | op::MIN | op::MAX | op::EQ | op::NE | op::LT | op::GE | op::MOV | op::MAD | op::DP2 | op::DP3 | op::DP4
                | op::FRC | op::EXP | op::LOG | op::RSQ | op::SQRT | op::RCP | op::ROUND_NE | op::ROUND_NI | op::ROUND_PI | op::ROUND_Z
                | op::DERIV_RTX | op::DERIV_RTY | op::DERIV_RTX_COARSE | op::DERIV_RTX_FINE | op::DERIV_RTY_COARSE | op::DERIV_RTY_FINE
                | op::SINCOS | op::MOVC | op::SWAPC
                | op::IADD | op::AND | op::OR | op::XOR | op::ISHL | op::ISHR | op::USHR | op::IMIN | op::IMAX | op::UMIN | op::UMAX
                | op::IEQ | op::INE | op::ILT | op::IGE | op::ULT | op::UGE | op::IMAD | op::UMAD | op::IMUL | op::UMUL | op::UDIV
                | op::UADDC | op::USUBB | op::INEG | op::NOT | op::COUNTBITS | op::FIRSTBIT_HI | op::FIRSTBIT_LO | op::FIRSTBIT_SHI
                | op::BFREV | op::UBFE | op::IBFE | op::BFI | op::FTOI | op::FTOU | op::ITOF | op::UTOF | op::F32TOF16 | op::F16TOF32
                | op::IF | op::ELSE | op::ENDIF | op::LOOP | op::ENDLOOP | op::BREAK | op::BREAKC | op::CONTINUE | op::CONTINUEC
                | op::SWITCH | op::CASE | op::DEFAULT | op::ENDSWITCH | op::NOP | op::RET | op::RETC | op::DISCARD
                | op::CALL | op::CALLC | op::LABEL
                | op::SAMPLE | op::SAMPLE_L | op::SAMPLE_B | op::SAMPLE_D | op::SAMPLE_C | op::SAMPLE_C_LZ
                | op::GATHER4 | op::GATHER4_C | op::GATHER4_PO | op::GATHER4_PO_C | op::LD | op::LD_MS | op::RESINFO | op::BUFINFO
                | op::SAMPLE_INFO | op::LOD | op::EVAL_SNAPPED | op::EVAL_SAMPLE_INDEX | op::EVAL_CENTROID
                | op::LD_UAV_TYPED | op::STORE_UAV_TYPED | op::LD_RAW | op::LD_STRUCTURED | op::STORE_RAW | op::STORE_STRUCTURED
                | op::ATOMIC_AND..=op::ATOMIC_UMIN | op::IMM_ATOMIC_ALLOC | op::IMM_ATOMIC_CONSUME | op::IMM_ATOMIC_IADD..=op::IMM_ATOMIC_UMIN
                | op::SYNC
        )
    };
    let file_ok = |o: &Operand| {
        let plain = matches!(
            o.file,
            file::TEMP
                | file::INPUT
                | file::OUTPUT
                | file::INDEXABLE_TEMP
                | file::IMMEDIATE32
                | file::SAMPLER
                | file::RESOURCE
                | file::CONSTANT_BUFFER
                | file::IMMEDIATE_CONSTANT_BUFFER
                | file::UNORDERED_ACCESS_VIEW
                | file::NULL
                | file::OUTPUT_DEPTH
                | file::OUTPUT_DEPTH_GREATER_EQUAL
                | file::OUTPUT_DEPTH_LESS_EQUAL
                | file::INPUT_COVERAGE_MASK
                | file::LABEL
        );
        let relative_ok = o.relative.iter().flatten().all(|r| matches!(r.file, file::TEMP | file::INPUT | file::INDEXABLE_TEMP | file::IMMEDIATE32));
        // v# of a pixel shader has one index.
        plain && relative_ok && !(o.file == file::INPUT && o.dims > 1)
    };
    program.instructions.iter().all(|i| opcode_ok(i.opcode)) && program.operands.iter().all(file_ok)
}

/// An open flow construct, with the lanes waiting on it.
#[derive(Clone, Copy, Debug)]
enum Frame {
    /// `saved`: the lanes at the `if` (back on at `endif`); `rest`: those
    /// waiting for the `else`.
    If { saved: u8, rest: u8, otherwise: u32, end: u32, in_else: bool },
    /// The lanes that broke out (on after `endloop`) and those that
    /// continued (on again at `endloop`); the first instruction of the
    /// body and the `endloop`.
    Loop { broken: u8, continued: u8, start: u32, end: u32 },
    /// The lanes in the switch, those that entered a case, those that
    /// broke out; each lane's value; the switch's table.
    Switch { lanes: u8, entered: u8, broken: u8, values: [u32; 4], table: u32 },
    /// A subroutine called (`call`, `callc`; GLSL's functions, #2054): the
    /// lanes at the call (back on when the subroutine is done) and the
    /// instruction after it. A `ret` in the subroutine turns its lanes off
    /// until then.
    Call { saved: u8, back: u32 },
}

/// How a quad's run goes: which lanes run, which are pixels.
#[derive(Clone, Copy, Debug)]
pub struct Lanes4 {
    /// The lanes whose results are wanted (bit per lane).
    pub pixels: u8,
    /// Run the other lanes as helpers, and take derivatives between
    /// lanes; otherwise only `pixels` run and every derivative is 0.
    pub derivatives: bool,
}

struct Machine<'a> {
    program: &'a Program,
    q: &'a mut Quad,
    bindings: &'a dyn Bindings,
    /// The lanes the current instruction runs for.
    mask: u8,
    derivatives: bool,
    /// The lanes whose results are wanted (`Lanes4::pixels`).
    pixels: u8,
}

fn lane_bits(mut g: impl FnMut(usize) -> bool) -> u8 {
    let mut bits = 0;
    for l in 0..4 {
        if g(l) {
            bits |= 1 << l;
        }
    }
    bits
}

fn map2(x: Lanes, y: Lanes, g: impl Fn(u32, u32) -> u32) -> Lanes {
    core::array::from_fn(|l| core::array::from_fn(|c| g(x[l][c], y[l][c])))
}

fn map3(x: Lanes, y: Lanes, z: Lanes, g: impl Fn(u32, u32, u32) -> u32) -> Lanes {
    core::array::from_fn(|l| core::array::from_fn(|c| g(x[l][c], y[l][c], z[l][c])))
}

fn map1(x: Lanes, g: impl Fn(u32) -> u32) -> Lanes {
    x.map(|r| r.map(&g))
}

/// Lanes by component, or components by lane: the other way round.
#[inline(always)]
fn transposed(x: &Lanes) -> Lanes {
    core::array::from_fn(|i| core::array::from_fn(|j| x[j][i]))
}

/// The derivatives (d/dx, d/dy) of `v` for lane `l`: its row's and its
/// column's differences (`coarse`: the top row's and the left column's).
/// As the pixel-at-a-time runs computed them: (neighbour - own) times 1
/// for an even x (y), -1 for an odd one (`y_up`: y the other way).
pub fn gradient(v: &[[f32; 4]; 4], l: usize, coarse: bool, y_up: bool) -> ([f32; 4], [f32; 4]) {
    let l = if coarse { 0 } else { l };
    let d = |own: usize, other: usize, sign: f32| -> [f32; 4] { core::array::from_fn(|c| (v[other][c] - v[own][c]) * sign) };
    let sx = if l & 1 == 0 { 1.0 } else { -1.0 };
    let sy = if (l & 2 == 0) != y_up { 1.0 } else { -1.0 };
    (d(l, l ^ 1, sx), d(l, l ^ 2, sy))
}

impl Machine<'_> {
    fn relative_index(&self, o: &Operand, dim: usize, l: usize) -> u32 {
        let Some(rel) = o.relative[dim] else { return o.index[dim] };
        let c = rel.component as usize & 3;
        let value = match rel.file {
            file::TEMP => self.q.temp(rel.index[0]).map_or(0, |r| r[c][l]),
            file::INPUT => self.q.inputs[l].get(rel.index[0] as usize).map_or(0, |r| r[c]),
            file::INDEXABLE_TEMP => self.q.indexable.get(rel.index[0] as usize).and_then(|x| x.get(rel.index[1] as usize)).map_or(0, |r| r[l][c]),
            _ => 0,
        };
        o.index[dim].wrapping_add(value)
    }

    fn fetch(&self, o: &Operand) -> Lanes {
        match o.file {
            file::TEMP => {
                if o.relative[0].is_none() {
                    self.q.temp(o.index[0]).map(transposed).unwrap_or_default()
                } else {
                    core::array::from_fn(|l| self.q.temp(self.relative_index(o, 0, l)).map_or([0; 4], |r| core::array::from_fn(|c| r[c][l])))
                }
            }
            file::INPUT => {
                let last = o.dims.saturating_sub(1) as usize;
                core::array::from_fn(|l| self.q.inputs[l].get(self.relative_index(o, last, l) as usize).copied().unwrap_or_default())
            }
            file::OUTPUT => core::array::from_fn(|l| self.q.outputs[l].get(self.relative_index(o, 0, l) as usize).copied().unwrap_or_default()),
            file::INDEXABLE_TEMP => {
                let x = self.q.indexable.get(o.index[0] as usize);
                core::array::from_fn(|l| x.and_then(|x| x.get(self.relative_index(o, 1, l) as usize)).map_or([0; 4], |r| r[l]))
            }
            file::IMMEDIATE32 | file::IMMEDIATE64 => [o.value; 4],
            file::CONSTANT_BUFFER => {
                if o.relative[0].is_none() && o.relative[1].is_none() {
                    [self.bindings.constant(o.index[0], o.index[1]); 4]
                } else {
                    core::array::from_fn(|l| self.bindings.constant(self.relative_index(o, 0, l), self.relative_index(o, 1, l)))
                }
            }
            file::IMMEDIATE_CONSTANT_BUFFER => {
                core::array::from_fn(|l| self.program.immediate.get(self.relative_index(o, 0, l) as usize).copied().unwrap_or_default())
            }
            file::INPUT_COVERAGE_MASK => [[1, 0, 0, 0]; 4],
            _ => [[0; 4]; 4],
        }
    }

    /// A source operand in the four lanes: swizzled, with its modifiers.
    fn src(&self, o: &Operand, int: bool) -> Lanes {
        let raw = self.fetch(o);
        let s = o.swizzle.map(|c| c as usize & 3);
        let mut v: Lanes = raw.map(|r| [r[s[0]], r[s[1]], r[s[2]], r[s[3]]]);
        if o.modifier != 0 {
            for x in v.iter_mut().flatten() {
                if int {
                    if o.modifier & 2 != 0 {
                        *x = (*x as i32).unsigned_abs();
                    }
                    if o.modifier & 1 != 0 {
                        *x = x.wrapping_neg();
                    }
                } else {
                    if o.modifier & 2 != 0 {
                        *x &= 0x7FFF_FFFF;
                    }
                    if o.modifier & 1 != 0 {
                        *x ^= 0x8000_0000;
                    }
                }
            }
        }
        v
    }

    fn srcf(&self, o: &Operand) -> [[f32; 4]; 4] {
        self.src(o, false).map(|r| r.map(f))
    }

    /// Write the lanes of the mask.
    fn write(&mut self, o: &Operand, v: Lanes, sat: bool) {
        let v = if sat { map1(v, saturate) } else { v };
        let (lanes, components) = (self.mask, o.mask);
        let put = |register: &mut [u32; 4], value: &[u32; 4]| {
            for c in 0..4 {
                if components & (1 << c) != 0 {
                    register[c] = value[c];
                }
            }
        };
        match o.file {
            file::TEMP => {
                if let Some(register) = self.q.temps[..self.q.temp_count].get_mut(o.index[0] as usize) {
                    if lanes == ALL && components == 0xF {
                        *register = transposed(&v);
                    } else {
                        for l in 0..4 {
                            if lanes & (1 << l) != 0 {
                                for c in 0..4 {
                                    if components & (1 << c) != 0 {
                                        register[c][l] = v[l][c];
                                    }
                                }
                            }
                        }
                    }
                }
            }
            file::OUTPUT => {
                for l in 0..4 {
                    if lanes & (1 << l) != 0 {
                        let index = self.relative_index(o, 0, l) as usize;
                        if let Some(register) = self.q.outputs[l].get_mut(index) {
                            put(register, &v[l]);
                        }
                    }
                }
            }
            file::INDEXABLE_TEMP => {
                for l in 0..4 {
                    if lanes & (1 << l) != 0 {
                        let index = self.relative_index(o, 1, l) as usize;
                        if let Some(register) = self.q.indexable.get_mut(o.index[0] as usize).and_then(|x| x.get_mut(index)) {
                            put(&mut register[l], &v[l]);
                        }
                    }
                }
            }
            file::OUTPUT_DEPTH | file::OUTPUT_DEPTH_GREATER_EQUAL | file::OUTPUT_DEPTH_LESS_EQUAL => {
                for l in 0..4 {
                    if lanes & (1 << l) != 0 {
                        self.q.depth[l] = Some(f(v[l][0]));
                    }
                }
            }
            _ => {}
        }
    }

    /// The lanes of the mask whose condition holds.
    fn test(&self, o: &Operand, nonzero: bool) -> u8 {
        let v = self.src(o, true);
        lane_bits(|l| (v[l][0] != 0) == nonzero) & self.mask
    }

    fn texel(resource: &Operand, v: [u32; 4]) -> [u32; 4] {
        core::array::from_fn(|i| v[resource.swizzle[i] as usize & 3])
    }

    /// The lanes that may write memory (UAVs) now: on, pixels, not
    /// discarded.
    fn writers(&self) -> u8 {
        self.mask & self.pixels & !self.q.discarded
    }

    /// A dword of a raw or structured buffer: UAV u# or resource t#.
    fn read_word(&self, o: &Operand, byte: u32) -> u32 {
        self.bindings.word(o.file == file::UNORDERED_ACCESS_VIEW, o.index[0], byte)
    }

    /// An atomic operation on a UAV location for lane `l`: `change` maps
    /// its value to the new one; the old one is returned.
    fn atomic(&self, target: &Operand, address: [u32; 4], change: impl FnOnce(u32) -> u32) -> u32 {
        let access = access(self.program, target);
        if access == super::decode::Access::Typed {
            let old = self.bindings.uav_load(target.index[0], address)[0];
            self.bindings.uav_store(target.index[0], address, [change(old), 0, 0, 0]);
            return old;
        }
        let byte = byte_address(access, address);
        let old = self.read_word(target, byte);
        self.bindings.set_word(target.index[0], byte, change(old));
        old
    }

    /// A derivative is taken: is any lane off, or discarded?
    fn note_derivative(&mut self) {
        if self.derivatives && (self.mask != ALL || self.q.discarded != 0) {
            self.q.divergent = true;
        }
    }

    /// Turn `lanes` off in the frames from `from` on (they left them: a
    /// break, continue, or ret).
    fn leave(&mut self, lanes: u8, from: usize) {
        for frame in self.q.frames[from..].iter_mut() {
            match frame {
                Frame::If { saved, rest, .. } => {
                    *saved &= !lanes;
                    *rest &= !lanes;
                }
                Frame::Loop { broken, continued, .. } => {
                    *broken &= !lanes;
                    *continued &= !lanes;
                }
                Frame::Switch { lanes: inside, broken, .. } => {
                    *inside &= !lanes;
                    *broken &= !lanes;
                }
                Frame::Call { saved, .. } => *saved &= !lanes,
            }
        }
    }

    /// The mask is empty: where the lanes waiting go on (an else, an
    /// endif, an endloop, the next case), or None when none are left.
    fn fall(&self, pc: usize) -> Option<usize> {
        match *self.q.frames.last()? {
            Frame::If { otherwise, end, in_else, .. } => Some(if !in_else && otherwise != u32::MAX { otherwise } else { end } as usize),
            Frame::Loop { end, .. } => Some(end as usize),
            Frame::Switch { table, .. } => {
                let table = &self.program.switches[table as usize];
                let next = table.cases.iter().map(|c| c.1).chain(table.default).filter(|&at| at as usize >= pc).min();
                Some(next.unwrap_or(table.end - 1) as usize)
            }
            // (Returned from by `settle!`, which restores its lanes.)
            Frame::Call { back, .. } => Some(back as usize),
        }
    }
}

/// Run `shader` once for the four lanes of `quad` (outputs zeroed first,
/// discards and depths reset).
pub fn execute_quad(shader: &Shader, quad: &mut Quad, bindings: &dyn Bindings, lanes: Lanes4) -> Result<(), String> {
    let program = &shader.program;
    quad.discarded = 0;
    quad.divergent = false;
    quad.depth = [None; 4];
    quad.frames.clear();
    for outputs in quad.outputs.iter_mut() {
        for o in outputs.iter_mut() {
            *o = [0; 4];
        }
    }
    let pixels = lanes.pixels & ALL;
    let start = if lanes.derivatives { ALL } else { pixels };
    if pixels == 0 {
        return Ok(());
    }
    let step_limit = quad.step_limit;
    // (A quad made for another shader has no room for this one's bank.)
    let plan = if quad.plain || quad.temps.len() < shader.plan.bank() { None } else { Some(&shader.plan) };
    if let Some(plan) = plan {
        plan.fill(&mut quad.temps, &quad.inputs, bindings);
    }
    let mut m = Machine { program, q: quad, bindings, mask: start, derivatives: lanes.derivatives, pixels };
    let mut pc = 0usize;
    let mut steps = 0u32;
    // Jump to where waiting lanes go on when the mask is empty; stop when
    // there are none.
    // A subroutine all of whose lanes returned (or left) is done: its
    // caller's lanes go on after the call.
    macro_rules! settle {
        () => {
            while m.mask == 0 {
                if let Some(&Frame::Call { saved, back }) = m.q.frames.last() {
                    m.q.frames.pop();
                    m.mask = saved;
                    pc = back as usize;
                    continue;
                }
                match m.fall(pc) {
                    Some(at) => pc = at,
                    None => return Ok(()),
                }
                break;
            }
        };
    }
    while pc < program.instructions.len() {
        steps += 1;
        if steps > step_limit {
            return Err("DXBC: the program runs too long".into());
        }
        if let Some(step) = plan.and_then(|p| p.at(program, pc)) {
            m.planned(step);
            pc += 1;
            continue;
        }
        let ins = program.instructions[pc];
        let ops = &program.operands[ins.first as usize..ins.first as usize + ins.count as usize];
        let here = pc;
        pc += 1;
        let sat = ins.saturate;
        let opcode = ins.opcode;
        match opcode {
            op::MOV | op::EVAL_SNAPPED | op::EVAL_SAMPLE_INDEX | op::EVAL_CENTROID => {
                let v = m.src(&ops[1], false);
                m.write(&ops[0], v, sat);
            }
            op::ADD | op::MUL | op::DIV | op::MIN | op::MAX | op::EQ | op::NE | op::LT | op::GE => {
                let (x, y) = (m.src(&ops[1], false), m.src(&ops[2], false));
                let v = map2(x, y, |x, y| float2(opcode, x, y));
                m.write(&ops[0], v, sat);
            }
            op::MAD => {
                let (x, y, z) = (m.src(&ops[1], false), m.src(&ops[2], false), m.src(&ops[3], false));
                m.write(&ops[0], map3(x, y, z, |x, y, z| b(f(x) * f(y) + f(z))), sat);
            }
            op::DP2 | op::DP3 | op::DP4 => {
                let n = (opcode - op::DP2 + 2) as usize;
                let (x, y) = (m.srcf(&ops[1]), m.srcf(&ops[2]));
                let v: Lanes = core::array::from_fn(|l| [dot(x[l], y[l], n); 4]);
                m.write(&ops[0], v, sat);
            }
            op::FRC | op::EXP | op::LOG | op::RSQ | op::SQRT | op::RCP | op::ROUND_NE | op::ROUND_NI | op::ROUND_PI | op::ROUND_Z => {
                let v = map1(m.src(&ops[1], false), |x| float1(opcode, x));
                m.write(&ops[0], v, sat);
            }
            op::DERIV_RTX | op::DERIV_RTY | op::DERIV_RTX_COARSE | op::DERIV_RTX_FINE | op::DERIV_RTY_COARSE | op::DERIV_RTY_FINE => {
                let value = m.srcf(&ops[1]);
                let along_x = matches!(opcode, op::DERIV_RTX | op::DERIV_RTX_COARSE | op::DERIV_RTX_FINE);
                let coarse = matches!(opcode, op::DERIV_RTX_COARSE | op::DERIV_RTY_COARSE);
                m.note_derivative();
                let v: Lanes = core::array::from_fn(|l| {
                    if !m.derivatives {
                        return [0; 4];
                    }
                    let (dx, dy) = gradient(&value, l, coarse, m.q.y_up);
                    if along_x { dx } else { dy }.map(b)
                });
                m.write(&ops[0], v, sat);
            }
            op::SINCOS => {
                let x = m.srcf(&ops[2]);
                m.write(&ops[0], x.map(|r| r.map(|x| b(x.sin()))), sat);
                m.write(&ops[1], x.map(|r| r.map(|x| b(x.cos()))), sat);
            }
            op::MOVC => {
                let (c, x, y) = (m.src(&ops[1], true), m.src(&ops[2], false), m.src(&ops[3], false));
                m.write(&ops[0], map3(c, x, y, |c, x, y| if c != 0 { x } else { y }), sat);
            }
            op::SWAPC => {
                let (c, x, y) = (m.src(&ops[2], true), m.src(&ops[3], false), m.src(&ops[4], false));
                let first = map3(c, x, y, |c, x, y| if c != 0 { y } else { x });
                let second = map3(c, x, y, |c, x, y| if c != 0 { x } else { y });
                m.write(&ops[0], first, sat);
                m.write(&ops[1], second, sat);
            }
            op::IADD | op::AND | op::OR | op::XOR | op::ISHL | op::ISHR | op::USHR | op::IMIN | op::IMAX | op::UMIN | op::UMAX | op::IEQ
            | op::INE | op::ILT | op::IGE | op::ULT | op::UGE => {
                let (x, y) = (m.src(&ops[1], true), m.src(&ops[2], true));
                let v = map2(x, y, |x, y| int2(opcode, x, y));
                m.write(&ops[0], v, false);
            }
            op::IMAD | op::UMAD => {
                let (x, y, z) = (m.src(&ops[1], true), m.src(&ops[2], true), m.src(&ops[3], true));
                m.write(&ops[0], map3(x, y, z, |x, y, z| x.wrapping_mul(y).wrapping_add(z)), false);
            }
            op::IMUL | op::UMUL => {
                let (x, y) = (m.src(&ops[2], true), m.src(&ops[3], true));
                let product = |x: u32, y: u32| {
                    if opcode == op::IMUL {
                        (i64::from(x as i32) * i64::from(y as i32)) as u64
                    } else {
                        u64::from(x) * u64::from(y)
                    }
                };
                let high = map2(x, y, |x, y| (product(x, y) >> 32) as u32);
                let low = map2(x, y, |x, y| product(x, y) as u32);
                m.write(&ops[0], high, false);
                m.write(&ops[1], low, false);
            }
            op::UDIV => {
                let (x, y) = (m.src(&ops[2], true), m.src(&ops[3], true));
                let quotient = map2(x, y, |x, y| x.checked_div(y).unwrap_or(u32::MAX));
                let remainder = map2(x, y, |x, y| x.checked_rem(y).unwrap_or(u32::MAX));
                m.write(&ops[0], quotient, false);
                m.write(&ops[1], remainder, false);
            }
            op::UADDC | op::USUBB => {
                let (x, y) = (m.src(&ops[2], true), m.src(&ops[3], true));
                let (result, carry) = if opcode == op::UADDC {
                    (map2(x, y, u32::wrapping_add), map2(x, y, |x, y| u32::from(x.checked_add(y).is_none())))
                } else {
                    (map2(x, y, u32::wrapping_sub), map2(x, y, |x, y| u32::from(x < y)))
                };
                m.write(&ops[0], result, false);
                m.write(&ops[1], carry, false);
            }
            op::INEG | op::NOT | op::COUNTBITS | op::FIRSTBIT_HI | op::FIRSTBIT_LO | op::FIRSTBIT_SHI | op::BFREV => {
                let v = map1(m.src(&ops[1], true), |x| int1(opcode, x));
                m.write(&ops[0], v, false);
            }
            op::UBFE | op::IBFE => {
                let (w, o, x) = (m.src(&ops[1], true), m.src(&ops[2], true), m.src(&ops[3], true));
                m.write(&ops[0], map3(w, o, x, |w, o, x| bit_extract(w, o, x, opcode == op::IBFE)), false);
            }
            op::BFI => {
                let (w, o, x, base) = (m.src(&ops[1], true), m.src(&ops[2], true), m.src(&ops[3], true), m.src(&ops[4], true));
                let v: Lanes = core::array::from_fn(|l| core::array::from_fn(|c| bfi(w[l][c], o[l][c], x[l][c], base[l][c])));
                m.write(&ops[0], v, false);
            }
            op::FTOI => {
                let v = m.srcf(&ops[1]).map(|r| r.map(|x| (x as i32) as u32));
                m.write(&ops[0], v, false);
            }
            op::FTOU => {
                let v = m.srcf(&ops[1]).map(|r| r.map(|x| x as u32));
                m.write(&ops[0], v, false);
            }
            op::ITOF => {
                let v = map1(m.src(&ops[1], true), |x| b(x as i32 as f32));
                m.write(&ops[0], v, sat);
            }
            op::UTOF => {
                let v = map1(m.src(&ops[1], true), |x| b(x as f32));
                m.write(&ops[0], v, sat);
            }
            op::F32TOF16 => {
                let v = m.srcf(&ops[1]).map(|r| r.map(f32_to_f16));
                m.write(&ops[0], v, false);
            }
            op::F16TOF32 => {
                let v = map1(m.src(&ops[1], true), |x| b(f16_to_f32(x & 0xFFFF)));
                m.write(&ops[0], v, sat);
            }
            // ── Flow, with an execution mask ──────────────────────────
            op::IF => {
                let taken = m.test(&ops[0], ins.nonzero);
                let target = ins.target as usize;
                let otherwise = target.checked_sub(1).filter(|&e| program.instructions.get(e).is_some_and(|i| i.opcode == op::ELSE));
                let end = otherwise.map_or(target, |e| program.instructions[e].target as usize);
                m.q.frames.push(Frame::If {
                    saved: m.mask,
                    rest: m.mask & !taken,
                    otherwise: otherwise.map_or(u32::MAX, |e| e as u32),
                    end: end as u32,
                    in_else: false,
                });
                m.mask = taken;
                settle!();
            }
            op::ELSE => {
                if let Some(Frame::If { rest, in_else, .. }) = m.q.frames.last_mut() {
                    m.mask = *rest;
                    *rest = 0;
                    *in_else = true;
                }
                settle!();
            }
            op::ENDIF => {
                if let Some(Frame::If { saved, .. }) = m.q.frames.pop() {
                    m.mask = saved;
                }
                settle!();
            }
            op::LOOP => {
                // The loop's target is the instruction after its endloop.
                m.q.frames.push(Frame::Loop { broken: 0, continued: 0, start: pc as u32, end: ins.target.saturating_sub(1) });
            }
            op::ENDLOOP => {
                let mut exit = None;
                if let Some(Frame::Loop { broken, continued, start, .. }) = m.q.frames.last_mut() {
                    m.mask |= *continued;
                    *continued = 0;
                    if m.mask != 0 {
                        pc = *start as usize;
                    } else {
                        exit = Some(*broken);
                    }
                }
                if let Some(broken) = exit {
                    m.mask = broken;
                    m.q.frames.pop();
                }
                settle!();
            }
            op::BREAK | op::BREAKC => {
                let leaving = if opcode == op::BREAKC { m.test(&ops[0], ins.nonzero) } else { m.mask };
                if leaving != 0 {
                    let k = m.q.frames.iter().rposition(|fr| !matches!(fr, Frame::If { .. }));
                    if let Some(k) = k {
                        m.leave(leaving, k + 1);
                        match &mut m.q.frames[k] {
                            Frame::Loop { broken, .. } | Frame::Switch { broken, .. } => *broken |= leaving,
                            Frame::If { .. } | Frame::Call { .. } => {}
                        }
                    }
                    m.mask &= !leaving;
                    settle!();
                }
            }
            op::CONTINUE | op::CONTINUEC => {
                let leaving = if opcode == op::CONTINUEC { m.test(&ops[0], ins.nonzero) } else { m.mask };
                if leaving != 0 {
                    if let Some(k) = m.q.frames.iter().rposition(|fr| matches!(fr, Frame::Loop { .. })) {
                        m.leave(leaving, k + 1);
                        if let Frame::Loop { continued, .. } = &mut m.q.frames[k] {
                            *continued |= leaving;
                        }
                    }
                    m.mask &= !leaving;
                    settle!();
                }
            }
            op::SWITCH => {
                let v = m.src(&ops[0], true);
                m.q.frames.push(Frame::Switch { lanes: m.mask, entered: 0, broken: 0, values: v.map(|r| r[0]), table: ins.target });
                m.mask = 0;
                settle!();
            }
            op::CASE | op::DEFAULT => {
                if let Some(&Frame::Switch { lanes, entered, values, table, .. }) = m.q.frames.last() {
                    let table = &program.switches[table as usize];
                    let joining = if opcode == op::CASE {
                        let value = ops.first().map_or(0, |o| o.value[0]);
                        lane_bits(|l| values[l] == value)
                    } else {
                        lane_bits(|l| !table.cases.iter().any(|c| c.0 == values[l]))
                    } & lanes
                        & !entered;
                    if let Some(Frame::Switch { entered, .. }) = m.q.frames.last_mut() {
                        *entered |= joining;
                    }
                    m.mask |= joining;
                }
                settle!();
            }
            op::ENDSWITCH => {
                if let Some(Frame::Switch { broken, .. }) = m.q.frames.pop() {
                    m.mask |= broken;
                }
                settle!();
            }
            op::NOP => {}
            op::RET | op::RETC => {
                let leaving = if opcode == op::RETC { m.test(&ops[0], ins.nonzero) } else { m.mask };
                if leaving != 0 {
                    // Out of the subroutine it is in (back on after its
                    // call), or out of the program.
                    let from = m.q.frames.iter().rposition(|fr| matches!(fr, Frame::Call { .. })).map_or(0, |k| k + 1);
                    m.leave(leaving, from);
                    m.mask &= !leaving;
                    settle!();
                }
            }
            // (As `exec` has it: the main part ends with its `ret`.)
            op::LABEL => {}
            op::CALL | op::CALLC => {
                let (lanes, label) = if opcode == op::CALLC { (m.test(&ops[0], ins.nonzero), &ops[1]) } else { (m.mask, &ops[0]) };
                if lanes != 0 {
                    let at = program.labels.get(label.index[0] as usize).copied().unwrap_or(u32::MAX);
                    if at == u32::MAX {
                        return Err(format!("DXBC: call to missing label {}", label.index[0]));
                    }
                    if m.q.frames.iter().filter(|fr| matches!(fr, Frame::Call { .. })).count() >= 32 {
                        return Err("DXBC: calls nest too deep".into());
                    }
                    m.q.frames.push(Frame::Call { saved: m.mask, back: pc as u32 });
                    m.mask = lanes;
                    pc = at as usize + 1;
                }
            }
            op::DISCARD => {
                let gone = m.test(&ops[0], ins.nonzero);
                if gone != 0 {
                    m.q.discarded |= gone & pixels;
                    if pixels & !m.q.discarded == 0 {
                        // No pixel left to shade or to take derivatives for.
                        return Ok(());
                    }
                    if !m.derivatives {
                        // Nobody needs these lanes' values: they stop.
                        m.leave(gone, 0);
                        m.mask &= !gone;
                        settle!();
                    }
                }
            }
            // ── Resources ─────────────────────────────────────────────
            op::SAMPLE | op::SAMPLE_L | op::SAMPLE_B | op::SAMPLE_D | op::SAMPLE_C | op::SAMPLE_C_LZ => {
                let coord = m.srcf(&ops[1]);
                let (resource, sampler) = (&ops[2], &ops[3]);
                let extra = ops.get(4).map(|o| m.srcf(o).map(|r| r[0])).unwrap_or([0.0; 4]);
                let (ddx_in, ddy_in) = match opcode {
                    op::SAMPLE_D => (ops.get(4).map(|o| m.srcf(o)).unwrap_or_default(), ops.get(5).map(|o| m.srcf(o)).unwrap_or_default()),
                    _ => ([[0.0; 4]; 4], [[0.0; 4]; 4]),
                };
                let offset = ins.offset.map(i32::from);
                if matches!(opcode, op::SAMPLE | op::SAMPLE_B | op::SAMPLE_C) {
                    m.note_derivative();
                }
                let mut out = [[0u32; 4]; 4];
                for l in 0..4 {
                    if m.mask & (1 << l) == 0 {
                        continue;
                    }
                    let implicit = |bias: f32| {
                        let (ddx, ddy) = if m.derivatives { gradient(&coord, l, false, m.q.y_up) } else { ([0.0; 4], [0.0; 4]) };
                        Lod::Gradient { ddx, ddy, bias }
                    };
                    let (lod, compare) = match opcode {
                        op::SAMPLE_L => (Lod::Level(extra[l]), None),
                        op::SAMPLE_B => (implicit(extra[l]), None),
                        op::SAMPLE_C => (implicit(0.0), Some(extra[l])),
                        op::SAMPLE_C_LZ => (Lod::Level(0.0), Some(extra[l])),
                        op::SAMPLE_D => (Lod::Gradient { ddx: ddx_in[l], ddy: ddy_in[l], bias: 0.0 }, None),
                        _ => (implicit(0.0), None),
                    };
                    let texel = m.bindings.sample(m.relative_index(resource, 0, l), m.relative_index(sampler, 0, l), coord[l], lod, compare, offset);
                    out[l] = Machine::texel(resource, texel.map(b));
                }
                m.write(&ops[0], out, sat);
            }
            op::GATHER4 | op::GATHER4_C | op::GATHER4_PO | op::GATHER4_PO_C => {
                let coord = m.srcf(&ops[1]);
                let programmable = matches!(opcode, op::GATHER4_PO | op::GATHER4_PO_C);
                let (offsets, rest) = if programmable {
                    let o = m.src(&ops[2], true);
                    (o.map(|o| core::array::from_fn(|i| if i < 2 { ((o[i] << 26) as i32) >> 26 } else { 0 })), &ops[3..])
                } else {
                    ([ins.offset.map(i32::from); 4], &ops[2..])
                };
                let (resource, sampler) = (&rest[0], &rest[1]);
                let compare = rest.get(2).map(|o| m.srcf(o).map(|r| r[0]));
                let channel = if compare.is_some() { 0 } else { u32::from(sampler.swizzle[0] & 3) };
                let mut out = [[0u32; 4]; 4];
                for l in 0..4 {
                    if m.mask & (1 << l) != 0 {
                        let texels = m.bindings.gather(
                            m.relative_index(resource, 0, l),
                            m.relative_index(sampler, 0, l),
                            coord[l],
                            channel,
                            compare.map(|c| c[l]),
                            offsets[l],
                        );
                        out[l] = Machine::texel(resource, texels.map(b));
                    }
                }
                m.write(&ops[0], out, sat);
            }
            op::LD | op::LD_MS => {
                let coord = m.src(&ops[1], true);
                let resource = &ops[2];
                let mut out = [[0u32; 4]; 4];
                for l in 0..4 {
                    if m.mask & (1 << l) != 0 {
                        let texel = m.bindings.load(m.relative_index(resource, 0, l), coord[l].map(|x| x as i32), ins.offset.map(i32::from));
                        out[l] = Machine::texel(resource, texel);
                    }
                }
                m.write(&ops[0], out, sat);
            }
            op::RESINFO => {
                let mip = m.src(&ops[1], true);
                let resource = &ops[2];
                let mut out = [[0u32; 4]; 4];
                for l in 0..4 {
                    if m.mask & (1 << l) != 0 {
                        let info = if resource.file == file::UNORDERED_ACCESS_VIEW {
                            m.bindings.uav_info(resource.index[0], mip[l][0])
                        } else {
                            m.bindings.resinfo(resource.index[0], mip[l][0])
                        };
                        let v = match ins.return_type {
                            1 => [b(1.0 / info[0]), b(1.0 / info[1]), b(1.0 / info[2]), b(info[3])],
                            2 => info.map(|x| x as u32),
                            _ => info.map(b),
                        };
                        out[l] = Machine::texel(resource, v);
                    }
                }
                m.write(&ops[0], out, sat);
            }
            op::BUFINFO => {
                let info = if ops[1].file == file::UNORDERED_ACCESS_VIEW {
                    m.bindings.uav_info(ops[1].index[0], 0)
                } else {
                    m.bindings.resinfo(ops[1].index[0], 0)
                };
                m.write(&ops[0], [[info[0] as u32; 4]; 4], false);
            }
            op::SAMPLE_INFO | op::LOD => m.write(&ops[0], [[0; 4]; 4], false),
            // ── UAVs (#322) ───────────────────────────────────────────
            op::LD_UAV_TYPED => {
                let address = m.src(&ops[1], true);
                let mut out = [[0u32; 4]; 4];
                for l in 0..4 {
                    if m.mask & (1 << l) != 0 {
                        out[l] = Machine::texel(&ops[2], m.bindings.uav_load(ops[2].index[0], address[l]));
                    }
                }
                m.write(&ops[0], out, false);
            }
            op::STORE_UAV_TYPED => {
                let (address, value) = (m.src(&ops[1], true), m.src(&ops[2], false));
                let writers = m.writers();
                for l in 0..4 {
                    if writers & (1 << l) != 0 {
                        m.bindings.uav_store(ops[0].index[0], address[l], value[l]);
                    }
                }
            }
            op::LD_RAW | op::LD_STRUCTURED => {
                let (index, member, source) = if opcode == op::LD_RAW {
                    (m.src(&ops[1], true), [[0; 4]; 4], &ops[2])
                } else {
                    (m.src(&ops[1], true), m.src(&ops[2], true), &ops[3])
                };
                let kind = access(program, source);
                let mut out = [[0u32; 4]; 4];
                for l in 0..4 {
                    if m.mask & (1 << l) != 0 {
                        let byte = byte_address(kind, [index[l][0], member[l][0], 0, 0]);
                        let words: [u32; 4] = core::array::from_fn(|i| m.read_word(source, byte.wrapping_add(4 * i as u32)));
                        out[l] = Machine::texel(source, words);
                    }
                }
                m.write(&ops[0], out, false);
            }
            op::STORE_RAW | op::STORE_STRUCTURED => {
                let (index, member, value) = if opcode == op::STORE_RAW {
                    (m.src(&ops[1], true), [[0; 4]; 4], m.src(&ops[2], false))
                } else {
                    (m.src(&ops[1], true), m.src(&ops[2], true), m.src(&ops[3], false))
                };
                let target = &ops[0];
                let kind = access(program, target);
                let writers = m.writers();
                for l in 0..4 {
                    if writers & (1 << l) != 0 {
                        let byte = byte_address(kind, [index[l][0], member[l][0], 0, 0]);
                        for (c, v) in value[l].iter().enumerate() {
                            if target.mask & (1 << c) != 0 {
                                m.bindings.set_word(target.index[0], byte.wrapping_add(4 * c as u32), *v);
                            }
                        }
                    }
                }
            }
            op::ATOMIC_AND..=op::ATOMIC_UMIN => {
                let target = &ops[0];
                let address = m.src(&ops[1], true);
                let x = m.src(&ops[2], true);
                let y = ops.get(3).map(|o| m.src(o, true)).unwrap_or_default();
                let writers = m.writers();
                for l in 0..4 {
                    if writers & (1 << l) != 0 {
                        m.atomic(target, address[l], |old| atomic_op(opcode, old, x[l][0], y[l][0]));
                    }
                }
            }
            op::IMM_ATOMIC_ALLOC | op::IMM_ATOMIC_CONSUME => {
                let writers = m.writers();
                let mut out = [[0u32; 4]; 4];
                for l in 0..4 {
                    if writers & (1 << l) != 0 {
                        out[l] = [m.bindings.counter(ops[1].index[0], opcode == op::IMM_ATOMIC_ALLOC); 4];
                    }
                }
                m.write(&ops[0], out, false);
            }
            op::IMM_ATOMIC_IADD..=op::IMM_ATOMIC_UMIN => {
                let target = &ops[1];
                let address = m.src(&ops[2], true);
                let x = m.src(&ops[3], true);
                let y = ops.get(4).map(|o| m.src(o, true)).unwrap_or_default();
                let writers = m.writers();
                let mut out = [[0u32; 4]; 4];
                for l in 0..4 {
                    if writers & (1 << l) != 0 {
                        out[l] = [m.atomic(target, address[l], |old| atomic_op(opcode, old, x[l][0], y[l][0])); 4];
                    }
                }
                m.write(&ops[0], out, false);
            }
            // A pixel shader's barrier is a memory fence: lanes run in
            // order already.
            op::SYNC => {}
            other => return Err(format!("DXBC: opcode {other} does not run a quad at a time (at {here})")),
        }
    }
    Ok(())
}
