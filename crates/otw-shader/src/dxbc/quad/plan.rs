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
//! opcode a loop of its own, and only the components written computed.
//! Everything else (flow, resources, derivatives, relative addressing)
//! runs as before. Each planned instruction does what `execute_quad`
//! does for it, bit for bit: the same functions for the arithmetic
//! (`float2`, `float1`, `int2`, `int1`, `dot`), the same modifiers, the
//! same saturation and the same writes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::{
    decode::{file, op, Instruction, Operand, Program},
    exec::{b, dot, f, float1, float2, int1, int2, saturate},
};
use super::{Lanes, Machine};

/// Where a planned source is read from.
#[derive(Clone, Copy, Debug)]
enum Register {
    Temp(usize),
    Input(usize),
    Immediate([u32; 4]),
    /// cb<slot>[index].
    Constant(u32, u32),
}

#[derive(Clone, Copy, Debug)]
struct Source {
    from: Register,
    swizzle: [u8; 4],
    modifier: u8,
}

/// Where a planned result is written.
#[derive(Clone, Copy, Debug)]
enum To {
    Temp(usize),
    Output(usize),
}

/// One planned instruction: its opcode, destination and its components,
/// whether it saturates, and its sources.
#[derive(Clone, Copy, Debug)]
pub struct Step {
    opcode: u16,
    to: To,
    mask: u8,
    saturate: bool,
    sources: [Source; 3],
    /// A mov of a whole register as it is (all components, in order, no
    /// modifier, no saturation).
    copy: bool,
}

/// The plan of a program: each instruction's step, or None for one that
/// runs as `execute_quad` decodes it.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    steps: Vec<Option<Step>>,
}

impl Plan {
    /// The plan of `program`, instruction by instruction.
    pub fn of(program: &Program) -> Plan {
        Plan { steps: program.instructions.iter().map(|ins| step(program, ins)).collect() }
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
}

/// The sources an opcode has (after its destination), and whether it is
/// planned at all.
fn sources(opcode: u16) -> Option<usize> {
    Some(match opcode {
        op::MOV | op::FRC | op::EXP | op::LOG | op::RSQ | op::SQRT | op::RCP | op::ROUND_NE | op::ROUND_NI | op::ROUND_PI | op::ROUND_Z => 1,
        op::INEG | op::NOT | op::COUNTBITS | op::FIRSTBIT_HI | op::FIRSTBIT_LO | op::FIRSTBIT_SHI | op::BFREV => 1,
        op::FTOI | op::FTOU | op::ITOF | op::UTOF => 1,
        op::ADD | op::MUL | op::DIV | op::MIN | op::MAX | op::EQ | op::NE | op::LT | op::GE | op::DP2 | op::DP3 | op::DP4 => 2,
        op::IADD | op::AND | op::OR | op::XOR | op::ISHL | op::ISHR | op::USHR | op::IMIN | op::IMAX | op::UMIN | op::UMAX | op::IEQ
        | op::INE | op::ILT | op::IGE | op::ULT | op::UGE => 2,
        op::MAD | op::MOVC | op::IMAD | op::UMAD => 3,
        _ => return None,
    })
}

fn source(program: &Program, o: &Operand) -> Option<Source> {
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
    Some(Source { from, swizzle: o.swizzle.map(|c| c & 3), modifier: o.modifier })
}

fn step(program: &Program, ins: &Instruction) -> Option<Step> {
    let count = sources(ins.opcode)?;
    let ops = program.operands.get(ins.first as usize..ins.first as usize + ins.count as usize)?;
    if ops.len() != count + 1 {
        return None;
    }
    let dst = &ops[0];
    if dst.relative.iter().any(Option::is_some) {
        return None;
    }
    let to = match dst.file {
        file::TEMP => To::Temp(dst.index[0] as usize),
        file::OUTPUT => To::Output(dst.index[0] as usize),
        _ => return None,
    };
    let unused = Source { from: Register::Immediate([0; 4]), swizzle: [0, 1, 2, 3], modifier: 0 };
    let mut sources = [unused; 3];
    for (slot, o) in sources.iter_mut().zip(&ops[1..]) {
        *slot = source(program, o)?;
    }
    let copy = ins.opcode == op::MOV && dst.mask == 0xF && !ins.saturate && sources[0].swizzle == [0, 1, 2, 3] && sources[0].modifier == 0;
    Some(Step { opcode: ins.opcode, to, mask: dst.mask, saturate: ins.saturate, sources, copy })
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

impl Machine<'_> {
    /// A planned source's register in the four lanes, with its modifiers
    /// (before its swizzle: a modifier changes every component alike).
    #[inline(always)]
    fn lanes(&self, s: &Source, int: bool) -> Lanes {
        let mut v = match s.from {
            Register::Temp(i) => self.q.temps.get(i).copied().unwrap_or_default(),
            Register::Input(i) => core::array::from_fn(|l| self.q.inputs[l].get(i).copied().unwrap_or_default()),
            Register::Immediate(v) => [v; 4],
            Register::Constant(slot, index) => [self.bindings.constant(slot, index); 4],
        };
        if s.modifier != 0 {
            for x in v.iter_mut().flatten() {
                *x = modified(*x, s.modifier, int);
            }
        }
        v
    }

    /// Write the components of `v` the step's mask names, in the lanes
    /// running, as `Machine::write` does.
    #[inline(always)]
    fn put(&mut self, s: &Step, v: &Lanes, sat: bool) {
        let (lanes, components) = (self.mask, s.mask);
        let put = |register: &mut [u32; 4], value: &[u32; 4]| {
            for c in 0..4 {
                if components & (1 << c) != 0 {
                    register[c] = if sat { saturate(value[c]) } else { value[c] };
                }
            }
        };
        match s.to {
            To::Temp(i) => {
                if let Some(register) = self.q.temps.get_mut(i) {
                    if lanes == super::ALL && components == 0xF && !sat {
                        *register = *v;
                        return;
                    }
                    for l in 0..4 {
                        if lanes & (1 << l) != 0 {
                            put(&mut register[l], &v[l]);
                        }
                    }
                }
            }
            To::Output(i) => {
                for l in 0..4 {
                    if lanes & (1 << l) != 0 {
                        if let Some(register) = self.q.outputs[l].get_mut(i) {
                            put(register, &v[l]);
                        }
                    }
                }
            }
        }
    }

    #[inline(always)]
    fn unary(&mut self, s: &Step, int: bool, sat: bool, g: impl Fn(u32) -> u32) {
        let x = self.lanes(&s.sources[0], int);
        let sx = s.sources[0].swizzle;
        let mut out: Lanes = [[0; 4]; 4];
        for c in 0..4 {
            if s.mask & (1 << c) != 0 {
                let cx = sx[c] as usize;
                for l in 0..4 {
                    out[l][c] = g(x[l][cx]);
                }
            }
        }
        self.put(s, &out, sat);
    }

    #[inline(always)]
    fn binary(&mut self, s: &Step, int: bool, sat: bool, g: impl Fn(u32, u32) -> u32) {
        let (x, y) = (self.lanes(&s.sources[0], int), self.lanes(&s.sources[1], int));
        let (sx, sy) = (s.sources[0].swizzle, s.sources[1].swizzle);
        let mut out: Lanes = [[0; 4]; 4];
        for c in 0..4 {
            if s.mask & (1 << c) != 0 {
                let (cx, cy) = (sx[c] as usize, sy[c] as usize);
                for l in 0..4 {
                    out[l][c] = g(x[l][cx], y[l][cy]);
                }
            }
        }
        self.put(s, &out, sat);
    }

    /// Three sources; `int_first`: the first is read as an integer (movc's
    /// condition), `int`: the other two.
    #[inline(always)]
    fn ternary(&mut self, s: &Step, int_first: bool, int: bool, sat: bool, g: impl Fn(u32, u32, u32) -> u32) {
        let (x, y, z) = (self.lanes(&s.sources[0], int_first), self.lanes(&s.sources[1], int), self.lanes(&s.sources[2], int));
        let (sx, sy, sz) = (s.sources[0].swizzle, s.sources[1].swizzle, s.sources[2].swizzle);
        let mut out: Lanes = [[0; 4]; 4];
        for c in 0..4 {
            if s.mask & (1 << c) != 0 {
                let (cx, cy, cz) = (sx[c] as usize, sy[c] as usize, sz[c] as usize);
                for l in 0..4 {
                    out[l][c] = g(x[l][cx], y[l][cy], z[l][cz]);
                }
            }
        }
        self.put(s, &out, sat);
    }

    /// dp2, dp3, dp4: the dot product of the first `n` components, in
    /// every component written.
    #[inline(always)]
    fn dot(&mut self, s: &Step, n: usize) {
        let (x, y) = (self.lanes(&s.sources[0], false), self.lanes(&s.sources[1], false));
        let (sx, sy) = (s.sources[0].swizzle, s.sources[1].swizzle);
        let mut out: Lanes = [[0; 4]; 4];
        for l in 0..4 {
            let a: [f32; 4] = core::array::from_fn(|i| f(x[l][sx[i] as usize]));
            let c: [f32; 4] = core::array::from_fn(|i| f(y[l][sy[i] as usize]));
            out[l] = [dot(a, c, n); 4];
        }
        self.put(s, &out, s.saturate);
    }

    /// Run a planned instruction.
    pub(super) fn planned(&mut self, s: &Step) {
        let sat = s.saturate;
        macro_rules! float2 {
            ($($o:ident)*) => {
                match s.opcode {
                    $(op::$o => return self.binary(s, false, sat, |x, y| float2(op::$o, x, y)),)*
                    _ => {}
                }
            };
        }
        macro_rules! float1 {
            ($($o:ident)*) => {
                match s.opcode {
                    $(op::$o => return self.unary(s, false, sat, |x| float1(op::$o, x)),)*
                    _ => {}
                }
            };
        }
        macro_rules! int2 {
            ($($o:ident)*) => {
                match s.opcode {
                    $(op::$o => return self.binary(s, true, false, |x, y| int2(op::$o, x, y)),)*
                    _ => {}
                }
            };
        }
        macro_rules! int1 {
            ($($o:ident)*) => {
                match s.opcode {
                    $(op::$o => return self.unary(s, true, false, |x| int1(op::$o, x)),)*
                    _ => {}
                }
            };
        }
        // The most common first (most of what OTW's HLSL compiler emits
        // is mov): a whole register copied needs no loop.
        if s.copy {
            let v = self.lanes(&s.sources[0], false);
            return self.put(s, &v, false);
        }
        match s.opcode {
            op::MOV => return self.unary(s, false, sat, |x| x),
            op::MAD => return self.ternary(s, false, false, sat, |x, y, z| b(f(x) * f(y) + f(z))),
            op::MOVC => return self.ternary(s, true, false, sat, |c, x, y| if c != 0 { x } else { y }),
            op::IMAD | op::UMAD => return self.ternary(s, true, true, false, |x, y, z| x.wrapping_mul(y).wrapping_add(z)),
            op::DP2 => return self.dot(s, 2),
            op::DP3 => return self.dot(s, 3),
            op::DP4 => return self.dot(s, 4),
            op::FTOI => return self.unary(s, false, false, |x| (f(x) as i32) as u32),
            op::FTOU => return self.unary(s, false, false, |x| f(x) as u32),
            op::ITOF => return self.unary(s, true, sat, |x| b(x as i32 as f32)),
            op::UTOF => return self.unary(s, true, sat, |x| b(x as f32)),
            _ => {}
        }
        float2!(ADD MUL DIV MIN MAX EQ NE LT GE);
        float1!(FRC EXP LOG RSQ SQRT RCP ROUND_NE ROUND_NI ROUND_PI ROUND_Z);
        int2!(IADD AND OR XOR ISHL ISHR USHR IMIN IMAX UMIN UMAX IEQ INE ILT IGE ULT UGE);
        int1!(INEG NOT COUNTBITS FIRSTBIT_HI FIRSTBIT_LO FIRSTBIT_SHI BFREV);
    }
}
