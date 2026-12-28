//! A straight run (`Straight`) made to run for many pixels at once
//! (#2140).
//!
//! A quad's step does a component of four lanes and costs a call, the
//! reading of its fields and the copies of its registers for them: a
//! fragment of egui's shader took most of its time there. A straight run
//! that takes no derivatives has nothing left that makes its lanes a
//! quad: every pixel runs the same instructions, whatever pixel it is.
//! [`Wide`] runs them for [`WIDE`] pixels at a time, a component of all
//! of them in a loop the compiler makes vector instructions of.
//!
//! Without flow, each value is written once and read later, so the run is
//! taken apart into values (one component of one step's result): copies
//! are the value copied, what depends on the draw's constants alone is
//! worked out when it is made, values nothing reads are dropped, and the
//! columns the rest live in are used again after their last reader. Each
//! operation is the scalar one of `exec` on each lane: the results are
//! the quads', bit for bit (a NaN stays a NaN).
//!
//! Only runs of planned steps and plain samples (`sample`) are taken, that
//! read no temporary before writing it: the others stay with the quads.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{
    super::super::{
        decode::{file, op, Program},
        exec::{b, f, float1, float2, int1, int2, saturate},
        Bindings, Lod, Shader,
    },
    super::Straight,
    modified, runner, Step, To,
};

/// Pixels a run takes at a time.
pub const WIDE: usize = 32;

/// One component of the pixels.
pub type Column = [u32; WIDE];

/// What does an operation: sources read from the columns, one written.
type Run = fn(&mut [Column], &Each);

/// An operation done for each pixel on its own.
#[derive(Clone, Copy)]
struct Each {
    run: Run,
    from: [u32; 3],
    modifier: [u8; 3],
    saturate: bool,
    to: u32,
}

/// A texture sampled at its coordinates' columns, without derivatives.
#[derive(Clone, Copy)]
struct Sample {
    texture: u32,
    sampler: u32,
    offset: [i32; 3],
    from: [u32; 4],
    /// The columns the texel's components go to (u32::MAX: not wanted).
    to: [u32; 4],
}

#[derive(Clone, Copy)]
enum Operation {
    Each(Each),
    Sample(Sample),
}

impl Operation {
    fn reads(&mut self) -> &mut [u32] {
        match self {
            Operation::Each(e) => {
                let count = e.from.iter().position(|&v| v == u32::MAX).unwrap_or(3);
                &mut e.from[..count]
            }
            Operation::Sample(s) => &mut s.from,
        }
    }

    fn writes(&mut self) -> &mut [u32] {
        match self {
            Operation::Each(e) => core::slice::from_mut(&mut e.to),
            Operation::Sample(s) => &mut s.to,
        }
    }
}

/// A program's straight run for [`WIDE`] pixels at a time (see the
/// module). Its columns: first one for each of [`Wide::inputs`], which the
/// caller fills, then the constants', then the values'.
pub struct Wide {
    inputs: Vec<(usize, usize)>,
    /// The constants' columns' values, after the inputs'.
    fixed: Vec<u32>,
    operations: Vec<Operation>,
    columns: usize,
    color: [usize; 4],
}

/// The values of a run while it is taken apart. A value is a number:
/// its place in `kinds`.
struct Values {
    kinds: Vec<Kind>,
    operations: Vec<Operation>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Component `.1` of input register `.0`.
    Input(usize, usize),
    Fixed(u32),
    Computed,
}

impl Values {
    fn get(&mut self, kind: Kind) -> u32 {
        let at = self.kinds.iter().position(|k| *k == kind && *k != Kind::Computed).unwrap_or_else(|| {
            self.kinds.push(kind);
            self.kinds.len() - 1
        });
        at as u32
    }

    fn fixed(&self, v: u32) -> Option<u32> {
        match self.kinds[v as usize] {
            Kind::Fixed(bits) => Some(bits),
            _ => None,
        }
    }

    fn computed(&mut self) -> u32 {
        self.kinds.push(Kind::Computed);
        self.kinds.len() as u32 - 1
    }

    /// The value of `run` on `sources` (value, modifier): worked out now
    /// when they are all constants.
    fn each(&mut self, run: Run, sources: &[(u32, u8)], saturate: bool) -> u32 {
        let mut each = Each { run, from: [u32::MAX; 3], modifier: [0; 3], saturate, to: 3 };
        if let Some(fixed) = sources.iter().map(|s| self.fixed(s.0)).collect::<Option<Vec<u32>>>() {
            let mut columns = [[0; WIDE]; 4];
            for (k, &x) in fixed.iter().enumerate() {
                columns[k] = [x; WIDE];
                (each.from[k], each.modifier[k]) = (k as u32, sources[k].1);
            }
            run(&mut columns, &each);
            return self.get(Kind::Fixed(columns[3][0]));
        }
        for (k, &(v, modifier)) in sources.iter().enumerate() {
            (each.from[k], each.modifier[k]) = (v, modifier);
        }
        each.to = self.computed();
        self.operations.push(Operation::Each(each));
        each.to
    }
}

impl Wide {
    /// `straight` (a run of `shader` made with `bindings`) for many pixels
    /// at a time, or None when it has steps this does not take.
    pub fn of(shader: &Shader, straight: &Straight, bindings: &dyn Bindings) -> Option<Wide> {
        let program = &shader.program;
        let plan = &shader.plan;
        let mut values = Values { kinds: Vec::new(), operations: Vec::new() };
        // The value each temporary's component holds, and output 0's.
        let mut temps: Vec<[Option<u32>; 4]> = vec![[None; 4]; plan.temps];
        let zero = values.get(Kind::Fixed(0));
        let mut color = [zero; 4];
        for s in straight.steps() {
            if s.left_out() {
                continue;
            }
            if !s.planned {
                sample(program, s, &mut values, &mut temps)?;
                continue;
            }
            let opcode = program.instructions[s.pc()].opcode;
            let count = runner(opcode)?.1;
            // Component `c` of source `k`, before its swizzle.
            let read = |values: &mut Values, temps: &[[Option<u32>; 4]], k: usize, c: usize| -> Option<(u32, u8)> {
                let (r, c) = (s.from[k] as usize, s.swizzle[k][c] as usize);
                let (inputs, constants) = (plan.temps, plan.temps + plan.inputs.len());
                let immediates = constants + plan.constants.len();
                let value = if r < inputs {
                    temps[r][c]?
                } else if r < constants {
                    values.get(Kind::Input(plan.inputs[r - inputs].0, c))
                } else if r < immediates {
                    let (slot, index) = plan.constants[r - constants];
                    values.get(Kind::Fixed(bindings.constant(slot, index)[c]))
                } else {
                    values.get(Kind::Fixed(plan.immediates[r - immediates][c]))
                };
                Some((value, s.modifier[k]))
            };
            // Every component's result before any is written.
            let mut results = [None; 4];
            let terms = match opcode {
                op::DP2 => 2,
                op::DP3 => 3,
                op::DP4 => 4,
                _ => 0,
            };
            if terms > 0 {
                // `dot`: the products added to 0 one after another.
                let mut sum = zero;
                for i in 0..terms {
                    let (x, y) = (read(&mut values, &temps, 0, i)?, read(&mut values, &temps, 1, i)?);
                    sum = values.each(mad, &[x, y, (sum, 0)], s.saturate && i == terms - 1);
                }
                results = [Some(sum); 4];
            } else {
                let run = operation(opcode)?;
                for c in (0..4).filter(|c| s.mask & (1 << c) != 0) {
                    let mut sources = [(0, 0); 3];
                    for (k, source) in sources.iter_mut().enumerate().take(count) {
                        *source = read(&mut values, &temps, k, c)?;
                    }
                    let copy = opcode == op::MOV && !s.saturate && sources[0].1 == 0;
                    results[c] = Some(if copy { sources[0].0 } else { values.each(run, &sources[..count], s.saturate) });
                }
            }
            for c in (0..4).filter(|c| s.mask & (1 << c) != 0) {
                match s.to {
                    To::Temp(t) => temps[t][c] = results[c],
                    To::Output(0) => color[c] = results[c]?,
                    // (Another draw buffer's: not this draw's.)
                    To::Output(_) => {}
                }
            }
        }
        Some(place(values, color))
    }

    /// The input registers' components it reads, (register, component),
    /// each one's column its place here.
    pub fn inputs(&self) -> &[(usize, usize)] {
        &self.inputs
    }

    /// The columns output 0's components are in after a run.
    pub fn color(&self) -> [usize; 4] {
        self.color
    }

    /// How many operations a run does.
    pub fn len(&self) -> usize {
        self.operations.len()
    }

    pub fn is_empty(&self) -> bool {
        self.operations.is_empty()
    }

    /// Columns to run in, the constants in theirs (a run leaves them, and
    /// the inputs', as they are).
    pub fn columns(&self) -> Vec<Column> {
        let mut columns = vec![[0; WIDE]; self.columns];
        for (column, &x) in columns.iter_mut().skip(self.inputs.len()).zip(&self.fixed) {
            *column = [x; WIDE];
        }
        columns
    }

    /// Run for the first `n` pixels of `columns` (`Wide::columns`, its
    /// inputs filled); what the lanes past them hold is of no use.
    pub fn run(&self, columns: &mut [Column], bindings: &dyn Bindings, n: usize) {
        for operation in &self.operations {
            match operation {
                Operation::Each(e) => (e.run)(columns, e),
                Operation::Sample(s) => {
                    let coord = s.from.map(|c| columns[c as usize].map(f));
                    let mut texels = [[0.0; WIDE]; 4];
                    bindings.sample_wide(s.texture, s.sampler, &coord, s.offset, n, &mut texels);
                    for (&to, texel) in s.to.iter().zip(&texels) {
                        if to != u32::MAX {
                            columns[to as usize] = texel.map(b);
                        }
                    }
                }
            }
        }
    }
}

/// A step that is not planned: a plain `sample` into a temporary.
fn sample(program: &Program, s: &Step, values: &mut Values, temps: &mut [[Option<u32>; 4]]) -> Option<()> {
    let ins = program.instructions[s.pc()];
    let ops = &program.operands[ins.first as usize..ins.first as usize + ins.count as usize];
    let [to, coord, resource, sampler] = ops else { return None };
    if ins.opcode != op::SAMPLE || ins.saturate || ops.iter().any(|o| o.relative.iter().any(Option::is_some)) {
        return None;
    }
    if to.file != file::TEMP || coord.modifier != 0 {
        return None;
    }
    let zero = values.get(Kind::Fixed(0));
    let mut from = [0; 4];
    for (i, (slot, &c)) in from.iter_mut().zip(&coord.swizzle).enumerate() {
        let (at, c) = (coord.index[0] as usize, c as usize & 3);
        *slot = match coord.file {
            // A 2D sample names a register whose z and w were never
            // written (the GLSL compiler's `vec2`), and does not read them.
            file::TEMP => match temps.get(at)?[c] {
                None if i >= 2 => zero,
                value => value?,
            },
            file::INPUT if coord.dims == 1 => values.get(Kind::Input(at, c)),
            _ => return None,
        };
    }
    let register = temps.get_mut(to.index[0] as usize)?;
    // The texel's components as the quads' run gives them to the
    // destination's (`Machine::texel`).
    let mut columns = [u32::MAX; 4];
    for c in (0..4).filter(|c| to.mask & (1 << c) != 0) {
        let texel = resource.swizzle[c] as usize & 3;
        if columns[texel] == u32::MAX {
            columns[texel] = values.computed();
        }
        register[c] = Some(columns[texel]);
    }
    let offset = ins.offset.map(i32::from);
    values.operations.push(Operation::Sample(Sample { texture: resource.index[0], sampler: sampler.index[0], offset, from, to: columns }));
    Some(())
}

/// The values a run needs in as few columns as they take: the ones
/// nothing reads dropped, a column used again after its last reader.
fn place(values: Values, color: [u32; 4]) -> Wide {
    let Values { kinds, mut operations } = values;
    // Which operation reads each value last (the results: past the end).
    let mut last = vec![0usize; kinds.len()];
    let mut needed = vec![false; kinds.len()];
    for &v in &color {
        (last[v as usize], needed[v as usize]) = (usize::MAX, true);
    }
    let mut keep = vec![true; operations.len()];
    for (i, operation) in operations.iter_mut().enumerate().rev() {
        keep[i] = operation.writes().iter().any(|&v| v != u32::MAX && needed[v as usize]);
        if !keep[i] {
            continue;
        }
        for &mut v in operation.reads() {
            last[v as usize] = last[v as usize].max(i);
            needed[v as usize] = true;
        }
    }
    let mut column = vec![u32::MAX; kinds.len()];
    let (mut inputs, mut fixed) = (Vec::new(), Vec::new());
    for (v, kind) in kinds.iter().enumerate() {
        if let (true, Kind::Input(register, c)) = (needed[v], *kind) {
            column[v] = inputs.len() as u32;
            inputs.push((register, c));
        }
    }
    for (v, kind) in kinds.iter().enumerate() {
        if let (true, Kind::Fixed(x)) = (needed[v], *kind) {
            column[v] = (inputs.len() + fixed.len()) as u32;
            fixed.push(x);
        }
    }
    let mut columns = inputs.len() + fixed.len();
    let mut free: Vec<u32> = Vec::new();
    let mut placed = Vec::new();
    for (i, mut operation) in operations.into_iter().enumerate() {
        if !keep[i] {
            continue;
        }
        // An operation reads its sources whole before it writes: its
        // result may take the column of one it is the last to read.
        let mut done: Vec<u32> = Vec::new();
        for v in operation.reads() {
            if kinds[*v as usize] == Kind::Computed && last[*v as usize] == i && !done.contains(&column[*v as usize]) {
                done.push(column[*v as usize]);
            }
            *v = column[*v as usize];
        }
        free.extend(done);
        for v in operation.writes() {
            if *v == u32::MAX {
                continue;
            }
            if !needed[*v as usize] {
                *v = u32::MAX;
                continue;
            }
            column[*v as usize] = free.pop().unwrap_or_else(|| {
                columns += 1;
                columns as u32 - 1
            });
            *v = column[*v as usize];
        }
        placed.push(operation);
    }
    Wide { color: color.map(|v| column[v as usize] as usize), inputs, fixed, operations: placed, columns }
}

/// The function that does an opcode for each pixel (`runner`'s opcodes,
/// but the dot products, which are taken apart).
fn operation(opcode: u16) -> Option<Run> {
    Some(match opcode {
        op::MOV => |m, e| unary(m, e, false, |x| x),
        op::FRC => |m, e| whole(m, e, |x, floor| x - floor),
        op::ROUND_NI => |m, e| whole(m, e, |_, floor| floor),
        op::EXP => float_1::<{ op::EXP }>,
        op::LOG => float_1::<{ op::LOG }>,
        op::RSQ => float_1::<{ op::RSQ }>,
        op::SQRT => float_1::<{ op::SQRT }>,
        op::RCP => float_1::<{ op::RCP }>,
        op::ROUND_NE => float_1::<{ op::ROUND_NE }>,
        op::ROUND_PI => float_1::<{ op::ROUND_PI }>,
        op::ROUND_Z => float_1::<{ op::ROUND_Z }>,
        op::INEG => int_1::<{ op::INEG }>,
        op::NOT => int_1::<{ op::NOT }>,
        op::COUNTBITS => int_1::<{ op::COUNTBITS }>,
        op::FIRSTBIT_HI => int_1::<{ op::FIRSTBIT_HI }>,
        op::FIRSTBIT_LO => int_1::<{ op::FIRSTBIT_LO }>,
        op::FIRSTBIT_SHI => int_1::<{ op::FIRSTBIT_SHI }>,
        op::BFREV => int_1::<{ op::BFREV }>,
        op::FTOI => |m, e| {
            let x = source(m, e, 0, false);
            put(m, e, x.map(|x| f(x) as i32 as u32), false)
        },
        op::FTOU => |m, e| {
            let x = source(m, e, 0, false);
            put(m, e, x.map(|x| f(x) as u32), false)
        },
        op::ITOF => |m, e| unary(m, e, true, |x| b(x as i32 as f32)),
        op::UTOF => |m, e| unary(m, e, true, |x| b(x as f32)),
        op::ADD => float_2::<{ op::ADD }>,
        op::MUL => float_2::<{ op::MUL }>,
        op::DIV => float_2::<{ op::DIV }>,
        op::MIN => float_2::<{ op::MIN }>,
        op::MAX => float_2::<{ op::MAX }>,
        op::EQ => float_2::<{ op::EQ }>,
        op::NE => float_2::<{ op::NE }>,
        op::LT => float_2::<{ op::LT }>,
        op::GE => float_2::<{ op::GE }>,
        op::IADD => int_2::<{ op::IADD }>,
        op::AND => int_2::<{ op::AND }>,
        op::OR => int_2::<{ op::OR }>,
        op::XOR => int_2::<{ op::XOR }>,
        op::ISHL => int_2::<{ op::ISHL }>,
        op::ISHR => int_2::<{ op::ISHR }>,
        op::USHR => int_2::<{ op::USHR }>,
        op::IMIN => int_2::<{ op::IMIN }>,
        op::IMAX => int_2::<{ op::IMAX }>,
        op::UMIN => int_2::<{ op::UMIN }>,
        op::UMAX => int_2::<{ op::UMAX }>,
        op::IEQ => int_2::<{ op::IEQ }>,
        op::INE => int_2::<{ op::INE }>,
        op::ILT => int_2::<{ op::ILT }>,
        op::IGE => int_2::<{ op::IGE }>,
        op::ULT => int_2::<{ op::ULT }>,
        op::UGE => int_2::<{ op::UGE }>,
        op::MAD => mad,
        op::MOVC => |m, e| ternary(m, e, true, false, |c, x, y| if c != 0 { x } else { y }),
        op::IMAD | op::UMAD => |m, e| ternary(m, e, true, true, |x, y, z| x.wrapping_mul(y).wrapping_add(z)),
        _ => return None,
    })
}

/// Source `k`'s column with its modifiers (`int`: as an integer's).
#[inline(always)]
fn source(m: &[Column], e: &Each, k: usize, int: bool) -> Column {
    let column = m[e.from[k] as usize];
    match e.modifier[k] {
        0 => column,
        modifier => column.map(|x| modified(x, modifier, int)),
    }
}

/// Write an operation's column. (An integer operation never saturates:
/// `Each::saturate` is ignored where the planned step ignores it.)
#[inline(always)]
fn put(m: &mut [Column], e: &Each, v: Column, float: bool) {
    m[e.to as usize] = if e.saturate && float { v.map(saturate) } else { v };
}

#[inline(always)]
fn unary(m: &mut [Column], e: &Each, int: bool, g: impl Fn(u32) -> u32) {
    let x = source(m, e, 0, int);
    put(m, e, x.map(g), true);
}

#[inline(always)]
fn ternary(m: &mut [Column], e: &Each, int_first: bool, int: bool, g: impl Fn(u32, u32, u32) -> u32) {
    let (x, y, z) = (source(m, e, 0, int_first), source(m, e, 1, int), source(m, e, 2, int));
    put(m, e, core::array::from_fn(|l| g(x[l], y[l], z[l])), !int);
}

fn float_1<const O: u16>(m: &mut [Column], e: &Each) {
    unary(m, e, false, |x| float1(O, x));
}

fn int_1<const O: u16>(m: &mut [Column], e: &Each) {
    let x = source(m, e, 0, true);
    put(m, e, x.map(|x| int1(O, x)), false);
}

fn float_2<const O: u16>(m: &mut [Column], e: &Each) {
    let (x, y) = (source(m, e, 0, false), source(m, e, 1, false));
    put(m, e, core::array::from_fn(|l| float2(O, x[l], y[l])), true);
}

fn int_2<const O: u16>(m: &mut [Column], e: &Each) {
    let (x, y) = (source(m, e, 0, true), source(m, e, 1, true));
    put(m, e, core::array::from_fn(|l| int2(O, x[l], y[l])), false);
}

fn mad(m: &mut [Column], e: &Each) {
    ternary(m, e, false, false, |x, y, z| b(f(x) * f(y) + f(z)));
}

/// An operation on a value and its floor.
#[inline(always)]
fn whole(m: &mut [Column], e: &Each, g: impl Fn(f32, f32) -> f32) {
    let x = source(m, e, 0, false).map(f);
    let floor = floors(&x);
    put(m, e, core::array::from_fn(|l| b(g(x[l], floor[l]))), true);
}

/// Below this, in size, every float plus `NEAREST` is rounded to a whole
/// number.
const SMALL: f32 = 4_194_304.0;
/// 1.5 * 2^23: the floats around it are the whole numbers.
const NEAREST: f32 = 12_582_912.0;

/// Each value's floor. `f32::floor` is a call a value on a processor
/// without SSE4.1 (which OTW does not ask for); small values, all there
/// are in practice, are rounded by an addition instead, all at once.
pub fn floors(x: &[f32; WIDE]) -> [f32; WIDE] {
    // (A NaN is not small.)
    if !x.iter().fold(true, |small, v| small & (v.abs() < SMALL)) {
        return x.map(f32::floor);
    }
    core::array::from_fn(|l| {
        let v = x[l];
        let near = (v + NEAREST) - NEAREST;
        let floor = near - if near > v { 1.0 } else { 0.0 };
        // -0's floor is -0.
        f32::from_bits(floor.to_bits() | (v.to_bits() & 0x8000_0000))
    })
}

/// [`Bindings::sample_wide`] a pixel at a time: `sample` without a level
/// of detail known.
pub fn sample_each<B: Bindings + ?Sized>(bindings: &B, texture: u32, sampler: u32, coord: &[[f32; WIDE]; 4], offset: [i32; 3], n: usize, out: &mut [[f32; WIDE]; 4]) {
    for l in 0..n.min(WIDE) {
        let texel = bindings.sample(texture, sampler, coord.map(|c| c[l]), Lod::Gradient { ddx: [0.0; 4], ddy: [0.0; 4], bias: 0.0 }, None, offset);
        for (column, x) in out.iter_mut().zip(texel) {
            column[l] = x;
        }
    }
}

#[cfg(test)]
mod tests;
