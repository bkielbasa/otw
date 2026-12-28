//! A quad program whose flow a draw's constants decide, run straight
//! (#2202).
//!
//! egui's fragment shader, as the GLSL compiler makes it, is 252
//! instructions in four subroutines: which of them run, and which arm of
//! each `if`, depends only on the draw's uniforms (`dithering`,
//! `predictable_texture_filtering`, the texture's flags). Every quad of a
//! draw goes the same way through it, yet each run did the flow again: the
//! `call`s and `ret`s with their frames, the `if`s with their masks and
//! each instruction's look-up in the plan.
//!
//! [`Straight::of`] runs the program once for a draw, with its constants,
//! and records the instructions that ran, in order, while it follows what
//! is the same in every lane: the constants and immediates, and the
//! temporaries computed only from them. When every condition the run
//! tested (`if`, `breakc`, `continuec`, `retc`, `callc`, `discard`,
//! `switch`) was such a value, every quad of the draw runs those same
//! instructions in that order, with the lanes it started with on
//! throughout (a uniform condition takes all running lanes or none), and
//! [`execute_straight`] runs just them: each planned step as the plan has
//! it, each other instruction as `execute_quad` runs it. Its results are
//! the interpreter's bit for bit; and the instructions the interpreter
//! steps through (flow included) are counted, so that a run fails past a
//! quad's step limit as the interpreter's does. A program whose flow
//! depends on its inputs, that discards, or that writes memory (a recording
//! run must change nothing) has no straight run, and runs as before.
//!
//! Without flow, the compiler's copies can go (`plan::trim`): their
//! readers read what they copied, and steps whose results nothing reads
//! are dropped.
//!
//! The constants and immediates of the plan's bank are the same for every
//! quad of the draw: a straight run fills them once into a quad's bank,
//! not once a quad.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::super::{
    decode::{file, op, Operand, Program},
    Bindings, Shader,
};
use super::{
    execute_quad,
    plan::{trim, Step},
    run, Lanes4, Machine, Quad, Watch, ALL,
};

/// The most instructions a straight run takes (a longer one, a loop's
/// turns unrolled, runs as before).
const LONGEST: usize = 4096;

/// Each straight run's own number (`Quad::filled`).
static NEXT: AtomicU64 = AtomicU64::new(1);

/// The instructions every quad of a draw runs, in order (see the module).
#[derive(Clone, Debug)]
pub struct Straight {
    steps: Vec<Step>,
    trimmed: usize,
    /// Instructions `execute_quad` steps through for a run (flow too).
    walked: u32,
    /// The program's length (a straight run is of one program).
    length: usize,
    id: u64,
}

impl Straight {
    /// The straight run of `shader` for a draw whose bindings are
    /// `bindings` (its constants: the run is good for them only), or None
    /// when its flow depends on more than them, it discards, or it writes
    /// memory.
    pub fn of(shader: &Shader, bindings: &dyn Bindings) -> Option<Straight> {
        let program = &shader.program;
        if !shader.quad || !shader.plan.fits(program) || program.instructions.iter().any(|i| writes_memory(i.opcode)) {
            return None;
        }
        let mut quad = Quad::new(shader);
        quad.step_limit = (4 * LONGEST) as u32;
        let mut recorder = Recorder { program, temps: program.temp_count as usize, uniform: shader.plan.uniform_bank(), steps: Vec::new(), walked: 0, ok: true };
        run(shader, &mut quad, bindings, Lanes4 { pixels: ALL, derivatives: false }, &mut recorder).ok()?;
        if !recorder.ok || quad.discarded != 0 || recorder.steps.len() > LONGEST {
            return None;
        }
        let mut steps = recorder.steps;
        let trimmed = trim(program, &mut steps, program.temp_count as usize);
        Some(Straight { steps, trimmed, walked: recorder.walked, length: program.instructions.len(), id: NEXT.fetch_add(1, Relaxed) })
    }

    /// How many of the instructions recorded it leaves out (`plan::trim`).
    pub fn trimmed(&self) -> usize {
        self.trimmed
    }

    /// Its instructions, in order (`plan::wide`).
    pub(super) fn steps(&self) -> &[Step] {
        &self.steps
    }

    /// How many instructions it runs.
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }
}

/// Opcodes that write memory (UAVs, their counters).
fn writes_memory(opcode: u16) -> bool {
    matches!(
        opcode,
        op::STORE_UAV_TYPED | op::STORE_RAW | op::STORE_STRUCTURED | op::ATOMIC_AND..=op::ATOMIC_UMIN | op::IMM_ATOMIC_ALLOC | op::IMM_ATOMIC_CONSUME | op::IMM_ATOMIC_IADD..=op::IMM_ATOMIC_UMIN
    )
}

/// What records a straight run: the steps, and which bank components
/// are the same in every lane (a bit per component of each register).
struct Recorder<'p> {
    program: &'p Program,
    temps: usize,
    uniform: Vec<u8>,
    steps: Vec<Step>,
    walked: u32,
    /// No condition so far depended on more than the constants.
    ok: bool,
}

impl Recorder<'_> {
    /// Component `c` of source `o` (before its swizzle) is the same in
    /// every lane.
    fn uniform(&self, o: &Operand, c: u8) -> bool {
        if o.relative.iter().any(Option::is_some) {
            return false;
        }
        match o.file {
            file::TEMP => (o.index[0] as usize) < self.temps && self.uniform.get(o.index[0] as usize).is_some_and(|bits| bits & (1 << (c & 3)) != 0),
            file::CONSTANT_BUFFER | file::IMMEDIATE32 | file::IMMEDIATE64 | file::IMMEDIATE_CONSTANT_BUFFER => true,
            _ => false,
        }
    }

    /// Destination `o` gets values that may differ between lanes.
    fn varies(&mut self, o: &Operand) {
        if o.file != file::TEMP {
            return;
        }
        if o.relative.iter().any(Option::is_some) {
            for bits in self.uniform.iter_mut().take(self.temps) {
                *bits = 0;
            }
        } else if (o.index[0] as usize) < self.temps {
            self.uniform[o.index[0] as usize] &= !o.mask;
        }
    }
}

impl Watch for Recorder<'_> {
    fn at(&mut self, _: &Machine<'_>, pc: usize, step: Option<&Step>) {
        self.walked += 1;
        if !self.ok {
            return;
        }
        let ins = self.program.instructions[pc];
        if let Some(s) = step {
            if s.left_out() {
                return;
            }
            if let Some((t, mask)) = s.temporary() {
                let mut bits = self.uniform[t] & !mask;
                for c in 0..4 {
                    if mask & (1 << c) != 0 && s.uniform_result(ins.opcode, c, &self.uniform) {
                        bits |= 1 << c;
                    }
                }
                self.uniform[t] = bits;
            }
            self.steps.push(*s);
            return;
        }
        let ops = &self.program.operands[ins.first as usize..ins.first as usize + ins.count as usize];
        match ins.opcode {
            // Their condition (the first source's first component, as
            // `Machine::test` reads it) decides for the lanes.
            op::IF | op::BREAKC | op::CONTINUEC | op::RETC | op::CALLC | op::DISCARD | op::SWITCH => {
                if !ops.first().is_some_and(|o| self.uniform(o, o.swizzle[0])) {
                    self.ok = false;
                }
            }
            op::ELSE | op::ENDIF | op::LOOP | op::ENDLOOP | op::BREAK | op::CONTINUE | op::CASE | op::DEFAULT | op::ENDSWITCH | op::NOP | op::RET | op::LABEL | op::CALL
            | op::SYNC => {}
            opcode => {
                // Values, samples, loads: what they write is taken to vary.
                let written = match opcode {
                    op::SWAPC | op::IMUL | op::UMUL | op::UDIV | op::UADDC | op::USUBB | op::SINCOS => 2,
                    _ => 1,
                };
                for o in ops.iter().take(written) {
                    self.varies(o);
                }
                self.steps.push(Step::other(decoded, pc as u32));
            }
        }
    }
}

/// An instruction the plan does not take, as `execute_quad` runs it.
fn decoded(m: &mut Machine<'_>, s: &Step) {
    let ins = m.program.instructions[s.pc()];
    let ops = &m.program.operands[ins.first as usize..ins.first as usize + ins.count as usize];
    m.data(ins, ops);
}

/// Run `shader` once for the four lanes of `quad` by its straight run
/// `straight` (made for this draw's bindings): what `execute_quad` does,
/// which it falls back to when the quad runs every instruction decoded
/// (`Quad::plain`), has no room for the plan, or would stop the run
/// before it ends (`Quad::step_limit`).
pub fn execute_straight(shader: &Shader, straight: &Straight, quad: &mut Quad, bindings: &dyn Bindings, lanes: Lanes4) -> Result<(), String> {
    let program = &shader.program;
    let bank = shader.plan.bank();
    if quad.plain || quad.temps.len() < bank || straight.walked > quad.step_limit || straight.length != program.instructions.len() {
        return execute_quad(shader, quad, bindings, lanes);
    }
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
    if pixels == 0 {
        return Ok(());
    }
    let start = if lanes.derivatives { ALL } else { pixels };
    shader.plan.fill_inputs(&mut quad.temps, &quad.inputs);
    if quad.filled != straight.id {
        shader.plan.fill_fixed(&mut quad.temps, bindings);
        quad.filled = straight.id;
    }
    let mut m = Machine { program, q: quad, bindings, mask: start, derivatives: lanes.derivatives, pixels };
    for s in &straight.steps {
        m.planned(s);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
