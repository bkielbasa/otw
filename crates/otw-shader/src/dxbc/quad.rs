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

mod data;
mod plan;
mod straight;
pub use plan::{wide, Plan};
pub use straight::{execute_straight, Straight};

use super::{
    decode::{file, op, Operand, Program},
    exec::{access, byte_address, f, saturate, STEP_LIMIT},
    Bindings, Shader,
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
    /// The straight run (`Straight::id`) whose constants and immediates
    /// the bank holds (0: none; any other run fills them itself).
    filled: u64,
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
            filled: 0,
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
        self.filled = 0;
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

/// What sees each instruction of a quad's run before it runs: nothing
/// (`execute_quad`), or what records a straight run (`straight`).
trait Watch {
    /// Instruction `pc` runs next, by its planned `step` when it has one.
    fn at(&mut self, m: &Machine<'_>, pc: usize, step: Option<&plan::Step>);
}

struct Unwatched;

impl Watch for Unwatched {
    #[inline(always)]
    fn at(&mut self, _: &Machine<'_>, _: usize, _: Option<&plan::Step>) {}
}

/// Run `shader` once for the four lanes of `quad` (outputs zeroed first,
/// discards and depths reset).
pub fn execute_quad(shader: &Shader, quad: &mut Quad, bindings: &dyn Bindings, lanes: Lanes4) -> Result<(), String> {
    run(shader, quad, bindings, lanes, &mut Unwatched)
}

/// `execute_quad`, each instruction shown to `watch` first.
fn run<W: Watch>(shader: &Shader, quad: &mut Quad, bindings: &dyn Bindings, lanes: Lanes4, watch: &mut W) -> Result<(), String> {
    let program = &shader.program;
    quad.filled = 0;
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
        let step = plan.and_then(|p| p.at(program, pc));
        watch.at(&m, pc, step);
        if let Some(step) = step {
            m.planned(step);
            pc += 1;
            continue;
        }
        let ins = program.instructions[pc];
        let ops = &program.operands[ins.first as usize..ins.first as usize + ins.count as usize];
        let here = pc;
        pc += 1;
        let opcode = ins.opcode;
        match opcode {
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
            // A pixel shader's barrier is a memory fence: lanes run in
            // order already.
            op::SYNC => {}
            // Values, resources and UAVs (`data`).
            other => {
                if !m.data(ins, ops) {
                    return Err(format!("DXBC: opcode {other} does not run a quad at a time (at {here})"));
                }
            }
        }
    }
    Ok(())
}
