//! Pixel programs that only mix the texels they sample (#161).
//!
//! Many pixel programs are a handful of texture reads combined by
//! constants: a texture drawn as it is, tinted, or a video's Y, U and V
//! planes turned into RGB by a matrix (VLC's OpenGL output). Run by the
//! interpreter, each pixel goes through every instruction's decoding,
//! swizzles and register files: a 1920x1080 frame of VLC's took seconds.
//!
//! [`Affine::analyse`] runs such a program once symbolically, for one
//! draw (its constants known): each register component becomes an affine
//! form, a constant plus a weighted sum of variables, the input components
//! and the components of each sample's texel. A program qualifies when it
//! is straight-line code of moves, additions, multiplications (by a
//! constant), dot products (with a constant) and samples whose coordinates
//! are affine in the inputs alone; anything else (flow, discard, depth,
//! saturation of a non-constant, a product of two variables...) and it
//! does not, and the interpreter runs it. [`Affine::run`] then shades a
//! pixel with a few multiply-adds and the samples themselves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{
    decode::{file, op, Operand, Program},
    Bindings, Lod,
};

/// A variable of the forms: an input component, or a texel component.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Var {
    /// v[register].component
    Input(u32, u8),
    /// Component of the n-th sample's texel.
    Texel(u32, u8),
}

/// constant + Σ weight · variable.
#[derive(Clone, Debug, Default, PartialEq)]
struct Form {
    constant: f32,
    terms: Vec<(Var, f32)>,
}

impl Form {
    fn constant(value: f32) -> Self {
        Self { constant: value, terms: Vec::new() }
    }

    fn var(var: Var) -> Self {
        Self { constant: 0.0, terms: vec![(var, 1.0)] }
    }

    fn is_constant(&self) -> bool {
        self.terms.is_empty()
    }

    fn scale(&self, by: f32) -> Self {
        Self { constant: self.constant * by, terms: self.terms.iter().map(|&(v, w)| (v, w * by)).collect() }
    }

    fn add(&self, other: &Form) -> Self {
        let mut out = self.clone();
        out.constant += other.constant;
        for &(v, w) in &other.terms {
            match out.terms.iter_mut().find(|(x, _)| *x == v) {
                Some((_, sum)) => *sum += w,
                None => out.terms.push((v, w)),
            }
        }
        out
    }

    /// The product, when one side is a constant.
    fn mul(&self, other: &Form) -> Option<Self> {
        if other.is_constant() {
            Some(self.scale(other.constant))
        } else if self.is_constant() {
            Some(other.scale(self.constant))
        } else {
            None
        }
    }
}

/// A form compiled against the run's slots: constant + Σ weight · slot.
#[derive(Clone, Debug, PartialEq)]
struct Compiled {
    constant: f32,
    terms: Vec<(u16, f32)>,
}

impl Compiled {
    #[inline]
    fn eval(&self, slots: &[f32]) -> f32 {
        let mut sum = self.constant;
        for &(slot, weight) in &self.terms {
            sum += weight * slots[slot as usize];
        }
        sum
    }
}

/// One sample of the program: where, from what, and which slots its texel
/// fills.
#[derive(Clone, Debug, PartialEq)]
struct Sample {
    texture: u32,
    sampler: u32,
    level: Option<f32>,
    coord: [Compiled; 2],
    /// First of its four texel slots.
    slot: u16,
}

/// A program reduced to affine forms for one draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Affine {
    /// The input components read, each with its slot.
    inputs: Vec<(u32, u8, u16)>,
    samples: Vec<Sample>,
    /// Each output register's four components.
    outputs: Vec<[Compiled; 4]>,
    slots: usize,
}

/// Programs this long are not looked at (none of the simple ones is).
const MAX_INSTRUCTIONS: usize = 256;

impl Affine {
    /// The program's affine forms, with constant buffers read through
    /// `bindings`; None when it is not such a program.
    pub fn analyse(program: &Program, bindings: &dyn Bindings) -> Option<Affine> {
        if program.instructions.len() > MAX_INSTRUCTIONS || program.writes_depth || program.uses_discard {
            return None;
        }
        let mut temps: Vec<Option<[Form; 4]>> = vec![None; program.temp_count as usize];
        let zero = || core::array::from_fn::<Form, 4, _>(|_| Form::constant(0.0));
        let mut outputs: Vec<[Form; 4]> = (0..program.output_count).map(|_| zero()).collect();
        let mut samples: Vec<(u32, u32, Option<f32>, [Form; 2])> = Vec::new();
        let mut calls: Vec<usize> = Vec::new();
        let mut pc = 0usize;
        let mut steps = 0usize;
        while pc < program.instructions.len() {
            steps += 1;
            if steps > 4 * MAX_INSTRUCTIONS {
                return None;
            }
            let ins = &program.instructions[pc];
            pc += 1;
            let ops = &program.operands[ins.first as usize..ins.first as usize + ins.count as usize];
            let value: [Form; 4] = match ins.opcode {
                op::MOV => source(&ops[1], &temps, bindings, program)?,
                op::ADD => {
                    let (x, y) = (source(&ops[1], &temps, bindings, program)?, source(&ops[2], &temps, bindings, program)?);
                    core::array::from_fn(|i| x[i].add(&y[i]))
                }
                op::MUL => {
                    let (x, y) = (source(&ops[1], &temps, bindings, program)?, source(&ops[2], &temps, bindings, program)?);
                    let v: Vec<Form> = (0..4).map(|i| x[i].mul(&y[i])).collect::<Option<_>>()?;
                    v.try_into().ok()?
                }
                op::MAD => {
                    let (x, y, z) = (
                        source(&ops[1], &temps, bindings, program)?,
                        source(&ops[2], &temps, bindings, program)?,
                        source(&ops[3], &temps, bindings, program)?,
                    );
                    let v: Vec<Form> = (0..4).map(|i| x[i].mul(&y[i]).map(|p| p.add(&z[i]))).collect::<Option<_>>()?;
                    v.try_into().ok()?
                }
                op::DP2 | op::DP3 | op::DP4 => {
                    let n = (ins.opcode - op::DP2 + 2) as usize;
                    let (x, y) = (source(&ops[1], &temps, bindings, program)?, source(&ops[2], &temps, bindings, program)?);
                    let mut sum = Form::constant(0.0);
                    for i in 0..n {
                        sum = sum.add(&x[i].mul(&y[i])?);
                    }
                    core::array::from_fn(|_| sum.clone())
                }
                op::SAMPLE | op::SAMPLE_L => {
                    // (A sixth operand is what a shadow sampler compares
                    // the depth with: the texel is not the answer, #2158.)
                    if ins.offset != [0; 3] || ops.len() > 5 {
                        return None;
                    }
                    let coord = source(&ops[1], &temps, bindings, program)?;
                    // Coordinates from the inputs alone (a texel's value
                    // as a coordinate is a dependent read).
                    if coord[..2].iter().any(|c| c.terms.iter().any(|(v, _)| matches!(v, Var::Texel(..)))) {
                        return None;
                    }
                    let level = match ins.opcode {
                        op::SAMPLE_L => {
                            let l = source(ops.get(4)?, &temps, bindings, program)?;
                            if !l[0].is_constant() {
                                return None;
                            }
                            Some(l[0].constant)
                        }
                        _ => None,
                    };
                    let (resource, sampler) = (&ops[2], &ops[3]);
                    let n = samples.len() as u32;
                    samples.push((resource.index[0], sampler.index[0], level, [coord[0].clone(), coord[1].clone()]));
                    core::array::from_fn(|i| Form::var(Var::Texel(n, resource.swizzle[i] & 3)))
                }
                op::NOP | op::LABEL => continue,
                // Functions (GLSL's, called once or more): followed.
                op::CALL => {
                    let at = *program.labels.get(ops.first()?.index[0] as usize)?;
                    if at == u32::MAX || calls.len() >= 32 {
                        return None;
                    }
                    calls.push(pc);
                    pc = at as usize;
                    continue;
                }
                op::RET => match calls.pop() {
                    Some(back) => {
                        pc = back;
                        continue;
                    }
                    None => break,
                },
                _ => return None,
            };
            // Saturation is affine only for constants.
            let value = if ins.saturate {
                if value.iter().any(|v| !v.is_constant()) {
                    return None;
                }
                value.map(|v| Form::constant(if v.constant > 0.0 { v.constant.min(1.0) } else { 0.0 }))
            } else {
                value
            };
            let dst = &ops[0];
            if dst.relative.iter().any(Option::is_some) {
                return None;
            }
            let register = match dst.file {
                file::TEMP => temps.get_mut(dst.index[0] as usize)?.get_or_insert_with(zero),
                file::OUTPUT => outputs.get_mut(dst.index[0] as usize)?,
                _ => return None,
            };
            for (c, v) in value.into_iter().enumerate() {
                if dst.mask & (1 << c) != 0 {
                    register[c] = v;
                }
            }
        }
        // Slots: the inputs read, then four per sample.
        let mut inputs: Vec<(u32, u8, u16)> = Vec::new();
        let slot_of = |var: Var, inputs: &mut Vec<(u32, u8, u16)>| -> u16 {
            match var {
                Var::Input(reg, c) => match inputs.iter().find(|(r, x, _)| *r == reg && *x == c) {
                    Some(&(_, _, s)) => s,
                    None => {
                        let s = inputs.len() as u16;
                        inputs.push((reg, c, s));
                        s
                    }
                },
                Var::Texel(n, c) => u16::MAX - (n as u16 * 4 + c as u16),
            }
        };
        let compile = |form: &Form, inputs: &mut Vec<(u32, u8, u16)>| Compiled {
            constant: form.constant,
            terms: form.terms.iter().filter(|(_, w)| *w != 0.0).map(|&(v, w)| (slot_of(v, inputs), w)).collect(),
        };
        let samples: Vec<Sample> = samples
            .iter()
            .map(|(texture, sampler, level, coord)| Sample {
                texture: *texture,
                sampler: *sampler,
                level: *level,
                coord: [compile(&coord[0], &mut inputs), compile(&coord[1], &mut inputs)],
                slot: 0,
            })
            .collect();
        let outputs: Vec<[Compiled; 4]> = outputs.iter().map(|o| core::array::from_fn(|i| compile(&o[i], &mut inputs))).collect();
        // Texel slots go after the inputs'.
        let base = inputs.len() as u16;
        let texel_slots = samples.len() as u16 * 4;
        let texel_slot = move |s: u16| if s > u16::MAX - texel_slots { base + (u16::MAX - s) } else { s };
        let fix = |c: &Compiled| Compiled { constant: c.constant, terms: c.terms.iter().map(|&(s, w)| (texel_slot(s), w)).collect() };
        let samples: Vec<Sample> = samples
            .into_iter()
            .enumerate()
            .map(|(n, s)| Sample { slot: base + n as u16 * 4, coord: [fix(&s.coord[0]), fix(&s.coord[1])], ..s })
            .collect();
        let outputs = outputs.iter().map(|o| o.each_ref().map(fix)).collect();
        let slots = base as usize + samples.len() * 4;
        Some(Affine { inputs, samples, outputs, slots })
    }

    /// How many samples a pixel takes.
    pub fn samples(&self) -> usize {
        self.samples.len()
    }

    /// A compiled form as a constant and terms.
    fn linear(&self, c: &Compiled) -> Linear {
        let base = self.inputs.len() as u16;
        let terms = c
            .terms
            .iter()
            .map(|&(slot, w)| {
                let term = if slot < base {
                    let (reg, comp, _) = self.inputs[slot as usize];
                    Term::Input(reg, comp)
                } else {
                    Term::Texel(((slot - base) / 4) as usize, ((slot - base) % 4) as u8)
                };
                (term, w)
            })
            .collect();
        Linear { constant: c.constant, terms }
    }

    /// Each sample: texture and sampler slots, explicit level, and its
    /// coordinates as forms of the inputs.
    pub fn sample_forms(&self) -> Vec<SampleForm> {
        self.samples
            .iter()
            .map(|s| SampleForm { texture: s.texture, sampler: s.sampler, level: s.level, coord: s.coord.each_ref().map(|c| self.linear(c)) })
            .collect()
    }

    /// Output register `reg`'s four components as forms.
    pub fn output_form(&self, reg: usize) -> Option<[Linear; 4]> {
        Some(self.outputs.get(reg)?.each_ref().map(|c| self.linear(c)))
    }
}

/// What a form's term weighs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Term {
    /// v[register].component
    Input(u32, u8),
    /// Component (0 red .. 3 alpha) of the n-th sample's texel.
    Texel(usize, u8),
}

/// constant + Σ weight · term.
#[derive(Clone, Debug, PartialEq)]
pub struct Linear {
    pub constant: f32,
    pub terms: Vec<(Term, f32)>,
}

/// A sample of an affine program.
#[derive(Clone, Debug, PartialEq)]
pub struct SampleForm {
    pub texture: u32,
    pub sampler: u32,
    pub level: Option<f32>,
    pub coord: [Linear; 2],
}

impl Affine {

    /// Shade a pixel: `input(register, component)` reads its inputs, the
    /// samples go through `bindings` (as the interpreter's do: the base
    /// level for an implicit one), and `outputs` gets every output
    /// register (as raw bits).
    pub fn run(&self, input: impl Fn(u32, u8) -> f32, bindings: &dyn Bindings, scratch: &mut Vec<f32>, outputs: &mut [[u32; 4]]) {
        scratch.resize(self.slots, 0.0);
        for &(reg, c, slot) in &self.inputs {
            scratch[slot as usize] = input(reg, c);
        }
        for s in &self.samples {
            let coord = [s.coord[0].eval(scratch), s.coord[1].eval(scratch), 0.0, 0.0];
            let lod = match s.level {
                Some(l) => Lod::Level(l),
                None => Lod::Gradient { ddx: [0.0; 4], ddy: [0.0; 4], bias: 0.0 },
            };
            let texel = bindings.sample(s.texture, s.sampler, coord, lod, None, [0; 3]);
            scratch[s.slot as usize..s.slot as usize + 4].copy_from_slice(&texel);
        }
        for (out, forms) in outputs.iter_mut().zip(&self.outputs) {
            for (c, form) in forms.iter().enumerate() {
                out[c] = form.eval(scratch).to_bits();
            }
        }
    }
}

/// A source operand's four components as forms (after its swizzle and
/// modifiers); None when it reads what forms cannot say.
fn source(o: &Operand, temps: &[Option<[Form; 4]>], bindings: &dyn Bindings, program: &Program) -> Option<[Form; 4]> {
    if o.relative.iter().any(Option::is_some) {
        return None;
    }
    let constant = |bits: [u32; 4]| -> [Form; 4] { bits.map(|b| Form::constant(f32::from_bits(b))) };
    let raw: [Form; 4] = match o.file {
        file::TEMP => temps.get(o.index[0] as usize)?.clone()?,
        file::INPUT if o.dims <= 1 => core::array::from_fn(|c| Form::var(Var::Input(o.index[0], c as u8))),
        file::IMMEDIATE32 => constant(o.value),
        file::CONSTANT_BUFFER => constant(bindings.constant(o.index[0], o.index[1])),
        file::IMMEDIATE_CONSTANT_BUFFER => constant(program.immediate.get(o.index[0] as usize).copied().unwrap_or_default()),
        _ => return None,
    };
    let mut v: [Form; 4] = core::array::from_fn(|i| raw[o.swizzle[i] as usize & 3].clone());
    if o.modifier & 2 != 0 {
        // |x|: only of a constant.
        for x in &mut v {
            if !x.is_constant() {
                return None;
            }
            x.constant = x.constant.abs();
        }
    }
    if o.modifier & 1 != 0 {
        v = v.map(|x| x.scale(-1.0));
    }
    Some(v)
}
