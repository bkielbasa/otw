//! A quad program's arithmetic, planned once per shader (#1799).
//!
//! `execute_quad` decodes each instruction as it reaches it: which
//! register file each operand is in, its swizzle, and the opcode, looked
//! up again for every one of the 16 values (four lanes, four components)
//! it computes; and it computes all four components whatever the write
//! mask keeps. For the instructions most of a pixel shader is made of
//! (float, integer and conversion arithmetic on temporaries, inputs,
//! immediates and constants, written to a temporary or an output) the
//! plan has that decided ahead: its operands' registers resolved, each
//! opcode a function of its own, and only the components written
//! computed. Everything else (flow, resources, derivatives, relative
//! addressing) runs as before. Each planned instruction does what
//! `execute_quad` does for it, bit for bit: the same functions for the
//! arithmetic (`float2`, `float1`, `int2`, `int1`, `dot`), the same
//! modifiers, the same saturation and the same writes.
//!
//! The steps work a component at a time across the four lanes (#1946).
//! Every source is a register of one bank, kept by component then lane
//! (`Quad::temps`): the program's temporaries first, then the inputs the
//! steps read (copied in, by component, when a quad starts), the
//! constants they read (read through the bindings once a quad, not once
//! a source) and the immediates (all three filled when a quad starts).
//! A source's component is then one load whatever it reads,
//! each step's loop is four lanes of one operation, and a step is run
//! through the function its opcode was given when it was planned.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::{
    decode::{file, op, Instruction, Operand, Program},
    exec::{b, dot, f, float1, float2, int1, int2, saturate},
};
use super::{Lanes, Machine};

mod forward;
mod trim;
pub(super) use trim::trim;
pub mod wide;

/// Where a source is read from, as planned (before the bank is laid out).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Register {
    Temp(usize),
    Input(usize),
    Immediate([u32; 4]),
    /// cb<slot>[index].
    Constant(u32, u32),
}

/// Where a planned result is written.
#[derive(Clone, Copy, Debug)]
enum To {
    Temp(usize),
    Output(usize),
}

/// What runs a step.
type Run = fn(&mut Machine<'_>, &Step);

/// One planned instruction: the function that runs it, its destination
/// and its components, whether it saturates, and its sources: their
/// registers in the bank, swizzles and modifiers.
#[derive(Clone, Copy, Debug)]
pub struct Step {
    run: Run,
    to: To,
    mask: u8,
    saturate: bool,
    from: [u32; 3],
    swizzle: [[u8; 4]; 3],
    modifier: [u8; 3],
    /// A copy left out (`forward`): it runs nothing.
    gone: bool,
    /// Its instruction.
    pc: u32,
    /// Planned (its fields say what it reads and writes), or `other`.
    planned: bool,
}

impl Step {
    /// A step that runs `run` for instruction `pc`, which is not planned
    /// (a straight run's other instructions: `run` decodes it).
    pub(super) fn other(run: Run, pc: u32) -> Step {
        Step { run, to: To::Temp(0), mask: 0, saturate: false, from: [0; 3], swizzle: [[0, 1, 2, 3]; 3], modifier: [0; 3], gone: false, pc, planned: false }
    }

    /// Its instruction.
    pub(super) fn pc(&self) -> usize {
        self.pc as usize
    }

    /// Whether it is a copy left out.
    pub(super) fn left_out(&self) -> bool {
        self.gone
    }

    /// The temporary it writes and the components it writes there (None
    /// for an output).
    pub(super) fn temporary(&self) -> Option<(usize, u8)> {
        match self.to {
            To::Temp(i) => Some((i, self.mask)),
            To::Output(_) => None,
        }
    }

    /// Whether what it writes to component `c` (of opcode `opcode`) is
    /// read only from bank components `uniform` marks (a bit per
    /// component of each bank register): the same in every lane.
    pub(super) fn uniform_result(&self, opcode: u16, c: usize, uniform: &[u8]) -> bool {
        let count = runner(opcode).map_or(3, |r| r.1);
        let dot = match opcode {
            op::DP2 => 2,
            op::DP3 => 3,
            op::DP4 => 4,
            _ => 0,
        };
        (0..count).all(|k| {
            let bits = uniform.get(self.from[k] as usize).copied().unwrap_or(0);
            let read = |i: usize| bits & (1 << self.swizzle[k][i]) != 0;
            if dot > 0 { (0..dot).all(read) } else { read(c) }
        })
    }
}

/// The plan of a program: each instruction's step, or None for one that
/// runs as `execute_quad` decodes it; and the bank's registers past the
/// temporaries.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    steps: Vec<Option<Step>>,
    temps: usize,
    /// Input registers the steps read, with the components they read.
    inputs: Vec<(usize, u8)>,
    /// Constant buffer registers the steps read, cb<slot>[index].
    constants: Vec<(u32, u32)>,
    immediates: Vec<[u32; 4]>,
    /// Copies left out (`forward`).
    left_out: usize,
}

impl Plan {
    /// The plan of `program`, instruction by instruction.
    pub fn of(program: &Program) -> Plan {
        let mut plan = Plan { temps: program.temp_count as usize, ..Plan::default() };
        let planned: Vec<Option<(Run, To, u8, bool, [(Register, [u8; 4], u8); 3])>> = program.instructions.iter().map(|ins| step(program, ins)).collect();
        // The bank: the registers the steps read past the temporaries.
        for (_, _, _, _, sources) in planned.iter().flatten() {
            for &(r, swizzle, _) in sources {
                match r {
                    Register::Input(i) => {
                        let read = swizzle.iter().fold(0u8, |m, &c| m | 1 << c);
                        match plan.inputs.iter_mut().find(|x| x.0 == i) {
                            Some(x) => x.1 |= read,
                            None => plan.inputs.push((i, read)),
                        }
                    }
                    Register::Constant(slot, index) if !plan.constants.contains(&(slot, index)) => plan.constants.push((slot, index)),
                    Register::Immediate(v) if !plan.immediates.contains(&v) => plan.immediates.push(v),
                    _ => {}
                }
            }
        }
        let (t, i, c) = (plan.temps, plan.inputs.len(), plan.constants.len());
        let place = |r: Register| -> u32 {
            (match r {
                Register::Temp(k) => k,
                Register::Input(k) => t + plan.inputs.iter().position(|x| x.0 == k).unwrap_or(0),
                Register::Constant(slot, index) => t + i + plan.constants.iter().position(|&x| x == (slot, index)).unwrap_or(0),
                Register::Immediate(v) => t + i + c + plan.immediates.iter().position(|&x| x == v).unwrap_or(0),
            }) as u32
        };
        plan.steps = planned
            .iter()
            .enumerate()
            .map(|(pc, p)| {
                p.map(|(run, to, mask, saturate, sources)| Step {
                    pc: pc as u32,
                    planned: true,
                    run,
                    to,
                    mask,
                    saturate,
                    from: sources.map(|s| place(s.0)),
                    swizzle: sources.map(|s| s.1),
                    modifier: sources.map(|s| s.2),
                    gone: false,
                })
            })
            .collect();
        plan.left_out = forward::copies(program, &mut plan.steps, plan.temps, skip);
        plan
    }

    /// The bank's registers: the temporaries and what the steps read.
    pub(super) fn bank(&self) -> usize {
        self.temps + self.inputs.len() + self.constants.len() + self.immediates.len()
    }

    /// The bank's registers that are the same in every lane of every quad
    /// of a draw before a run starts, a bit per component: its constants
    /// and immediates (not its temporaries or inputs).
    pub(super) fn uniform_bank(&self) -> Vec<u8> {
        let varying = self.temps + self.inputs.len();
        (0..self.bank()).map(|r| if r < varying { 0 } else { 0xF }).collect()
    }

    /// Whether it is a plan of `program` (made for it, of its length).
    pub(super) fn fits(&self, program: &Program) -> bool {
        self.steps.len() == program.instructions.len()
    }

    /// A quad's inputs, the constants and the immediates into `bank`,
    /// before it runs.
    pub(super) fn fill(&self, bank: &mut [Lanes], inputs: &[Vec<[u32; 4]>; 4], bindings: &dyn super::Bindings) {
        self.fill_inputs(bank, inputs);
        self.fill_fixed(bank, bindings);
    }

    /// A quad's inputs into `bank` (`fill`'s first part).
    #[inline]
    pub(super) fn fill_inputs(&self, bank: &mut [Lanes], inputs: &[Vec<[u32; 4]>; 4]) {
        let at = self.temps;
        for (register, &(i, read)) in bank.iter_mut().skip(at).zip(&self.inputs) {
            for c in 0..4 {
                if read & (1 << c) != 0 {
                    register[c] = core::array::from_fn(|l| inputs[l].get(i).map_or(0, |r| r[c]));
                }
            }
        }
    }

    /// The constants and the immediates into `bank` (`fill`'s second
    /// part: the same for every quad of a draw).
    pub(super) fn fill_fixed(&self, bank: &mut [Lanes], bindings: &dyn super::Bindings) {
        let at = self.temps + self.inputs.len();
        for (register, &(slot, index)) in bank.iter_mut().skip(at).zip(&self.constants) {
            *register = bindings.constant(slot, index).map(|x| [x; 4]);
        }
        let at = at + self.constants.len();
        for (register, v) in bank.iter_mut().skip(at).zip(&self.immediates) {
            *register = v.map(|x| [x; 4]);
        }
    }

    /// Instruction `pc`'s step, for a plan of `program`.
    #[inline]
    pub(super) fn at(&self, program: &Program, pc: usize) -> Option<&Step> {
        if self.steps.len() != program.instructions.len() {
            return None;
        }
        self.steps.get(pc)?.as_ref()
    }

    /// How many of the program's instructions are planned.
    pub fn planned(&self) -> usize {
        self.steps.iter().flatten().count()
    }

    /// How many of the planned copies are left out: their readers read
    /// what they copied.
    pub fn left_out(&self) -> usize {
        self.left_out
    }
}

/// The function that runs an opcode, and how many sources it has (after
/// its destination); None for an opcode that is not planned.
fn runner(opcode: u16) -> Option<(Run, usize)> {
    Some(match opcode {
        op::MOV => (mov, 1),
        op::FRC => (float_1::<{ op::FRC }>, 1),
        op::EXP => (float_1::<{ op::EXP }>, 1),
        op::LOG => (float_1::<{ op::LOG }>, 1),
        op::RSQ => (float_1::<{ op::RSQ }>, 1),
        op::SQRT => (float_1::<{ op::SQRT }>, 1),
        op::RCP => (float_1::<{ op::RCP }>, 1),
        op::ROUND_NE => (float_1::<{ op::ROUND_NE }>, 1),
        op::ROUND_NI => (float_1::<{ op::ROUND_NI }>, 1),
        op::ROUND_PI => (float_1::<{ op::ROUND_PI }>, 1),
        op::ROUND_Z => (float_1::<{ op::ROUND_Z }>, 1),
        op::INEG => (int_1::<{ op::INEG }>, 1),
        op::NOT => (int_1::<{ op::NOT }>, 1),
        op::COUNTBITS => (int_1::<{ op::COUNTBITS }>, 1),
        op::FIRSTBIT_HI => (int_1::<{ op::FIRSTBIT_HI }>, 1),
        op::FIRSTBIT_LO => (int_1::<{ op::FIRSTBIT_LO }>, 1),
        op::FIRSTBIT_SHI => (int_1::<{ op::FIRSTBIT_SHI }>, 1),
        op::BFREV => (int_1::<{ op::BFREV }>, 1),
        op::FTOI => (ftoi, 1),
        op::FTOU => (ftou, 1),
        op::ITOF => (itof, 1),
        op::UTOF => (utof, 1),
        op::ADD => (float_2::<{ op::ADD }>, 2),
        op::MUL => (float_2::<{ op::MUL }>, 2),
        op::DIV => (float_2::<{ op::DIV }>, 2),
        op::MIN => (float_2::<{ op::MIN }>, 2),
        op::MAX => (float_2::<{ op::MAX }>, 2),
        op::EQ => (float_2::<{ op::EQ }>, 2),
        op::NE => (float_2::<{ op::NE }>, 2),
        op::LT => (float_2::<{ op::LT }>, 2),
        op::GE => (float_2::<{ op::GE }>, 2),
        op::DP2 => (dp::<2>, 2),
        op::DP3 => (dp::<3>, 2),
        op::DP4 => (dp::<4>, 2),
        op::IADD => (int_2::<{ op::IADD }>, 2),
        op::AND => (int_2::<{ op::AND }>, 2),
        op::OR => (int_2::<{ op::OR }>, 2),
        op::XOR => (int_2::<{ op::XOR }>, 2),
        op::ISHL => (int_2::<{ op::ISHL }>, 2),
        op::ISHR => (int_2::<{ op::ISHR }>, 2),
        op::USHR => (int_2::<{ op::USHR }>, 2),
        op::IMIN => (int_2::<{ op::IMIN }>, 2),
        op::IMAX => (int_2::<{ op::IMAX }>, 2),
        op::UMIN => (int_2::<{ op::UMIN }>, 2),
        op::UMAX => (int_2::<{ op::UMAX }>, 2),
        op::IEQ => (int_2::<{ op::IEQ }>, 2),
        op::INE => (int_2::<{ op::INE }>, 2),
        op::ILT => (int_2::<{ op::ILT }>, 2),
        op::IGE => (int_2::<{ op::IGE }>, 2),
        op::ULT => (int_2::<{ op::ULT }>, 2),
        op::UGE => (int_2::<{ op::UGE }>, 2),
        op::MAD => (mad, 3),
        op::MOVC => (movc, 3),
        op::IMAD | op::UMAD => (imad, 3),
        _ => return None,
    })
}

fn source(program: &Program, o: &Operand) -> Option<(Register, [u8; 4], u8)> {
    if o.relative.iter().any(Option::is_some) {
        return None;
    }
    let from = match o.file {
        file::TEMP if (o.index[0] as usize) < program.temp_count as usize => Register::Temp(o.index[0] as usize),
        file::INPUT if o.dims == 1 => Register::Input(o.index[0] as usize),
        file::IMMEDIATE32 => Register::Immediate(o.value),
        file::CONSTANT_BUFFER => Register::Constant(o.index[0], o.index[1]),
        _ => return None,
    };
    Some((from, o.swizzle.map(|c| c & 3), o.modifier))
}

#[allow(clippy::type_complexity)]
fn step(program: &Program, ins: &Instruction) -> Option<(Run, To, u8, bool, [(Register, [u8; 4], u8); 3])> {
    let (run, count) = runner(ins.opcode)?;
    let ops = program.operands.get(ins.first as usize..ins.first as usize + ins.count as usize)?;
    if ops.len() != count + 1 {
        return None;
    }
    let dst = &ops[0];
    if dst.relative.iter().any(Option::is_some) {
        return None;
    }
    let to = match dst.file {
        file::TEMP if (dst.index[0] as usize) < program.temp_count as usize => To::Temp(dst.index[0] as usize),
        file::OUTPUT => To::Output(dst.index[0] as usize),
        _ => return None,
    };
    // An unused source: the first temporary (a program planned has one),
    // never read.
    let mut sources = [(Register::Temp(0), [0, 1, 2, 3], 0); 3];
    for (slot, o) in sources.iter_mut().zip(&ops[1..]) {
        *slot = source(program, o)?;
    }
    if count < 3 && program.temp_count == 0 {
        // No temporary to point the unused sources at: an immediate.
        for slot in sources.iter_mut().skip(count) {
            *slot = (Register::Immediate([0; 4]), [0, 1, 2, 3], 0);
        }
    }
    Some((run, to, dst.mask, ins.saturate, sources))
}

/// A source value with its modifiers, as `Machine::src` applies them
/// (integer negation and absolute value for integer instructions).
#[inline(always)]
fn modified(x: u32, modifier: u8, int: bool) -> u32 {
    if modifier == 0 {
        return x;
    }
    let mut x = x;
    if int {
        if modifier & 2 != 0 {
            x = (x as i32).unsigned_abs();
        }
        if modifier & 1 != 0 {
            x = x.wrapping_neg();
        }
    } else {
        if modifier & 2 != 0 {
            x &= 0x7FFF_FFFF;
        }
        if modifier & 1 != 0 {
            x ^= 0x8000_0000;
        }
    }
    x
}

/// A copy left out (see `forward`): its readers read its source.
fn skip(_: &mut Machine<'_>, _: &Step) {}

fn mov(m: &mut Machine<'_>, s: &Step) {
    m.unary(s, false, s.saturate, |x| x)
}

fn float_1<const O: u16>(m: &mut Machine<'_>, s: &Step) {
    m.unary(s, false, s.saturate, |x| float1(O, x))
}

fn int_1<const O: u16>(m: &mut Machine<'_>, s: &Step) {
    m.unary(s, true, false, |x| int1(O, x))
}

fn float_2<const O: u16>(m: &mut Machine<'_>, s: &Step) {
    m.binary(s, false, s.saturate, |x, y| float2(O, x, y))
}

fn int_2<const O: u16>(m: &mut Machine<'_>, s: &Step) {
    m.binary(s, true, false, |x, y| int2(O, x, y))
}

fn ftoi(m: &mut Machine<'_>, s: &Step) {
    m.unary(s, false, false, |x| (f(x) as i32) as u32)
}

fn ftou(m: &mut Machine<'_>, s: &Step) {
    m.unary(s, false, false, |x| f(x) as u32)
}

fn itof(m: &mut Machine<'_>, s: &Step) {
    m.unary(s, true, s.saturate, |x| b(x as i32 as f32))
}

fn utof(m: &mut Machine<'_>, s: &Step) {
    m.unary(s, true, s.saturate, |x| b(x as f32))
}

fn mad(m: &mut Machine<'_>, s: &Step) {
    m.ternary(s, false, false, s.saturate, |x, y, z| b(f(x) * f(y) + f(z)))
}

fn movc(m: &mut Machine<'_>, s: &Step) {
    m.ternary(s, true, false, s.saturate, |c, x, y| if c != 0 { x } else { y })
}

fn imad(m: &mut Machine<'_>, s: &Step) {
    m.ternary(s, true, true, false, |x, y, z| x.wrapping_mul(y).wrapping_add(z))
}

fn dp<const N: usize>(m: &mut Machine<'_>, s: &Step) {
    m.dot(s, N)
}

impl Machine<'_> {
    /// Component `c` of source `k` (through its swizzle) in the four
    /// lanes, with its modifiers: one load from the bank.
    #[inline(always)]
    fn column(&self, s: &Step, k: usize, c: usize, int: bool) -> [u32; 4] {
        let v = match self.q.temps.get(s.from[k] as usize) {
            Some(r) => r[s.swizzle[k][c] as usize],
            None => [0; 4],
        };
        let modifier = s.modifier[k];
        if modifier != 0 {
            v.map(|x| modified(x, modifier, int))
        } else {
            v
        }
    }

    /// Write the components of `v` (by component, then lane) the step's
    /// mask names, in the lanes running, as `Machine::write` does.
    #[inline(always)]
    fn put(&mut self, s: &Step, v: &Lanes, sat: bool) {
        let (lanes, components) = (self.mask, s.mask);
        match s.to {
            To::Temp(i) => {
                if let Some(register) = self.q.temps.get_mut(i) {
                    for c in 0..4 {
                        if components & (1 << c) == 0 {
                            continue;
                        }
                        let value = if sat { v[c].map(saturate) } else { v[c] };
                        if lanes == super::ALL {
                            register[c] = value;
                        } else {
                            for l in 0..4 {
                                if lanes & (1 << l) != 0 {
                                    register[c][l] = value[l];
                                }
                            }
                        }
                    }
                }
            }
            To::Output(i) => {
                for l in 0..4 {
                    if lanes & (1 << l) != 0 {
                        if let Some(register) = self.q.outputs[l].get_mut(i) {
                            for c in 0..4 {
                                if components & (1 << c) != 0 {
                                    register[c] = if sat { saturate(v[c][l]) } else { v[c][l] };
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[inline(always)]
    fn unary(&mut self, s: &Step, int: bool, sat: bool, g: impl Fn(u32) -> u32) {
        let mut out: Lanes = [[0; 4]; 4];
        for c in 0..4 {
            if s.mask & (1 << c) != 0 {
                out[c] = self.column(s, 0, c, int).map(&g);
            }
        }
        self.put(s, &out, sat);
    }

    #[inline(always)]
    fn binary(&mut self, s: &Step, int: bool, sat: bool, g: impl Fn(u32, u32) -> u32) {
        let mut out: Lanes = [[0; 4]; 4];
        for c in 0..4 {
            if s.mask & (1 << c) != 0 {
                let (x, y) = (self.column(s, 0, c, int), self.column(s, 1, c, int));
                out[c] = core::array::from_fn(|l| g(x[l], y[l]));
            }
        }
        self.put(s, &out, sat);
    }

    /// Three sources; `int_first`: the first is read as an integer (movc's
    /// condition), `int`: the other two.
    #[inline(always)]
    fn ternary(&mut self, s: &Step, int_first: bool, int: bool, sat: bool, g: impl Fn(u32, u32, u32) -> u32) {
        let mut out: Lanes = [[0; 4]; 4];
        for c in 0..4 {
            if s.mask & (1 << c) != 0 {
                let (x, y, z) = (self.column(s, 0, c, int_first), self.column(s, 1, c, int), self.column(s, 2, c, int));
                out[c] = core::array::from_fn(|l| g(x[l], y[l], z[l]));
            }
        }
        self.put(s, &out, sat);
    }

    /// dp2, dp3, dp4: the dot product of the first `n` components, in
    /// every component written.
    #[inline(always)]
    fn dot(&mut self, s: &Step, n: usize) {
        let mut a = [[0.0f32; 4]; 4];
        let mut c = [[0.0f32; 4]; 4];
        for i in 0..n {
            let (x, y) = (self.column(s, 0, i, false), self.column(s, 1, i, false));
            for l in 0..4 {
                a[l][i] = f(x[l]);
                c[l][i] = f(y[l]);
            }
        }
        let d: [u32; 4] = core::array::from_fn(|l| dot(a[l], c[l], n));
        self.put(s, &[d; 4], s.saturate);
    }

    /// Run a planned instruction.
    #[inline(always)]
    pub(super) fn planned(&mut self, s: &Step) {
        (s.run)(self, s)
    }
}
