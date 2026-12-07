//! Running a decoded program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{
    decode::{file, op, Operand, Program},
    Bindings, Derivatives, Invocation, Lod, Shader,
};

/// Instructions one run may take before it is taken for a runaway loop.
const STEP_LIMIT: u32 = 4_000_000;

const TRUE: u32 = 0xFFFF_FFFF;

fn f(bits: u32) -> f32 {
    f32::from_bits(bits)
}

fn b(value: f32) -> u32 {
    value.to_bits()
}

fn flag(test: bool) -> u32 {
    if test { TRUE } else { 0 }
}

fn saturate(bits: u32) -> u32 {
    let v = f(bits);
    // NaN becomes 0.
    b(if v > 0.0 { if v < 1.0 { v } else { 1.0 } } else { 0.0 })
}

/// A float as a half's bits (round to nearest even), in the low 16 bits.
pub(crate) fn f32_to_f16(value: f32) -> u32 {
    let bits = value.to_bits();
    let sign = (bits >> 16) & 0x8000;
    let exponent = ((bits >> 23) & 0xFF) as i32;
    let mantissa = bits & 0x7F_FFFF;
    if exponent == 0xFF {
        return sign | 0x7C00 | if mantissa != 0 { 0x200 } else { 0 };
    }
    let e = exponent - 127 + 15;
    if e >= 0x1F {
        return sign | 0x7C00;
    }
    if e <= 0 {
        if e < -10 {
            return sign;
        }
        let m = mantissa | 0x80_0000;
        let shift = (14 - e) as u32;
        let half = m >> shift;
        let rest = m & ((1 << shift) - 1);
        let midpoint = 1 << (shift - 1);
        let round = u32::from(rest > midpoint || (rest == midpoint && half & 1 == 1));
        return sign | (half + round);
    }
    let half = ((e as u32) << 10) | (mantissa >> 13);
    let rest = mantissa & 0x1FFF;
    let round = u32::from(rest > 0x1000 || (rest == 0x1000 && half & 1 == 1));
    sign | (half + round)
}

/// A half's bits (the low 16) as a float.
pub(crate) fn f16_to_f32(half: u32) -> f32 {
    let sign = (half & 0x8000) << 16;
    let exponent = (half >> 10) & 0x1F;
    let mantissa = half & 0x3FF;
    let bits = match exponent {
        0 if mantissa == 0 => sign,
        0 => {
            // Subnormal: normalise.
            let mut e = 127 - 15 + 1;
            let mut m = mantissa;
            while m & 0x400 == 0 {
                m <<= 1;
                e -= 1;
            }
            sign | ((e as u32) << 23) | ((m & 0x3FF) << 13)
        }
        0x1F => sign | 0x7F80_0000 | (mantissa << 13),
        _ => sign | ((exponent + 127 - 15) << 23) | (mantissa << 13),
    };
    f32::from_bits(bits)
}

fn bit_extract(width: u32, offset: u32, value: u32, signed: bool) -> u32 {
    let (width, offset) = (width & 31, offset & 31);
    if width == 0 {
        return 0;
    }
    if width + offset < 32 {
        let up = value << (32 - width - offset);
        if signed { ((up as i32) >> (32 - width)) as u32 } else { up >> (32 - width) }
    } else if signed {
        ((value as i32) >> offset) as u32
    } else {
        value >> offset
    }
}

struct Machine<'a> {
    program: &'a Program,
    inv: &'a mut Invocation,
    bindings: &'a dyn Bindings,
}

impl Machine<'_> {
    fn relative_index(&self, o: &Operand, dim: usize) -> u32 {
        let Some(rel) = o.relative[dim] else { return o.index[dim] };
        let c = rel.component as usize & 3;
        let value = match rel.file {
            file::TEMP => self.inv.temps.get(rel.index[0] as usize).map_or(0, |r| r[c]),
            file::INPUT => self.inv.inputs.get(rel.index[0] as usize).map_or(0, |r| r[c]),
            file::INDEXABLE_TEMP => self
                .inv
                .indexable
                .get(rel.index[0] as usize)
                .and_then(|x| x.get(rel.index[1] as usize))
                .map_or(0, |r| r[c]),
            file::IMMEDIATE32 => 0,
            _ => 0,
        };
        o.index[dim].wrapping_add(value)
    }

    /// An operand's register, before swizzle and modifiers.
    fn fetch(&self, o: &Operand) -> [u32; 4] {
        let last = o.dims.saturating_sub(1) as usize;
        match o.file {
            file::TEMP => self.inv.temps.get(self.relative_index(o, 0) as usize).copied().unwrap_or_default(),
            file::INPUT if o.dims == 2 => {
                // A geometry shader's v[vertex][register].
                let index = self.relative_index(o, 0) as usize * self.inv.vertex_stride + self.relative_index(o, 1) as usize;
                self.inv.inputs.get(index).copied().unwrap_or_default()
            }
            file::INPUT => self.inv.inputs.get(self.relative_index(o, last) as usize).copied().unwrap_or_default(),
            file::INPUT_PRIMITIVEID => [self.inv.primitive_id, 0, 0, 0],
            file::OUTPUT => self.inv.outputs.get(self.relative_index(o, 0) as usize).copied().unwrap_or_default(),
            file::INDEXABLE_TEMP => self
                .inv
                .indexable
                .get(o.index[0] as usize)
                .and_then(|x| x.get(self.relative_index(o, 1) as usize))
                .copied()
                .unwrap_or_default(),
            file::IMMEDIATE32 => o.value,
            file::CONSTANT_BUFFER => self.bindings.constant(o.index[0], self.relative_index(o, 1)),
            file::IMMEDIATE_CONSTANT_BUFFER => {
                self.program.immediate.get(self.relative_index(o, 0) as usize).copied().unwrap_or_default()
            }
            _ => [0; 4],
        }
    }

    /// A source operand: swizzled, with its modifiers (integer negation
    /// for integer instructions).
    fn src(&self, o: &Operand, int: bool) -> [u32; 4] {
        let raw = self.fetch(o);
        let mut v: [u32; 4] = core::array::from_fn(|i| raw[o.swizzle[i] as usize & 3]);
        if o.modifier != 0 {
            for x in &mut v {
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

    fn srcf(&self, o: &Operand) -> [f32; 4] {
        self.src(o, false).map(f)
    }

    fn write(&mut self, o: &Operand, v: [u32; 4], sat: bool) {
        let v = if sat { v.map(saturate) } else { v };
        let target = match o.file {
            file::TEMP => self.inv.temps.get_mut(o.index[0] as usize),
            file::OUTPUT => {
                let index = self.relative_index(o, 0) as usize;
                self.inv.outputs.get_mut(index)
            }
            file::INDEXABLE_TEMP => {
                let index = self.relative_index(o, 1) as usize;
                self.inv.indexable.get_mut(o.index[0] as usize).and_then(|x| x.get_mut(index))
            }
            file::OUTPUT_DEPTH | file::OUTPUT_DEPTH_GREATER_EQUAL | file::OUTPUT_DEPTH_LESS_EQUAL => {
                self.inv.depth = Some(f(v[0]));
                None
            }
            _ => None,
        };
        if let Some(register) = target {
            for (c, value) in v.iter().enumerate() {
                if o.mask & (1 << c) != 0 {
                    register[c] = *value;
                }
            }
        }
    }

    fn test(&self, o: &Operand, nonzero: bool) -> bool {
        (self.src(o, true)[0] != 0) == nonzero
    }

    /// A texel result through the resource operand's swizzle.
    fn texel(resource: &Operand, v: [u32; 4]) -> [u32; 4] {
        core::array::from_fn(|i| v[resource.swizzle[i] as usize & 3])
    }
}

fn map1(a: [u32; 4], g: impl Fn(u32) -> u32) -> [u32; 4] {
    a.map(g)
}

fn map2(a: [u32; 4], c: [u32; 4], g: impl Fn(u32, u32) -> u32) -> [u32; 4] {
    core::array::from_fn(|i| g(a[i], c[i]))
}

fn map3(a: [u32; 4], c: [u32; 4], d: [u32; 4], g: impl Fn(u32, u32, u32) -> u32) -> [u32; 4] {
    core::array::from_fn(|i| g(a[i], c[i], d[i]))
}

fn dot(a: [f32; 4], c: [f32; 4], n: usize) -> u32 {
    let mut sum = 0.0f32;
    for i in 0..n {
        sum += a[i] * c[i];
    }
    b(sum)
}

/// Run `shader` once over `invocation` (outputs zeroed first, and the
/// discard and depth results reset).
pub fn execute(shader: &Shader, invocation: &mut Invocation, bindings: &dyn Bindings) -> Result<(), String> {
    let program = &shader.program;
    invocation.discarded = false;
    invocation.depth = None;
    invocation.calls.clear();
    invocation.emitted.clear();
    match &mut invocation.derivatives {
        Derivatives::Record(values) => values.clear(),
        Derivatives::Use { at, .. } => *at = 0,
        Derivatives::Off => {}
    }
    for o in invocation.outputs.iter_mut() {
        *o = [0; 4];
    }
    let limit = if shader.stage == super::Stage::Geometry { shader.max_output_vertices().clamp(1, 1024) as usize } else { 0 };
    let mut m = Machine { program, inv: invocation, bindings };
    let mut pc = 0usize;
    let mut steps = 0u32;
    while pc < program.instructions.len() {
        steps += 1;
        if steps > STEP_LIMIT {
            return Err("DXBC: the program runs too long".into());
        }
        let ins = program.instructions[pc];
        let ops = &program.operands[ins.first as usize..ins.first as usize + ins.count as usize];
        pc += 1;
        let sat = ins.saturate;
        let opcode = ins.opcode;
        match opcode {
            // ── Float arithmetic ──────────────────────────────────────
            op::MOV => {
                let v = m.src(&ops[1], false);
                m.write(&ops[0], v, sat);
            }
            op::ADD | op::MUL | op::DIV | op::MIN | op::MAX | op::EQ | op::NE | op::LT | op::GE => {
                let (x, y) = (m.src(&ops[1], false), m.src(&ops[2], false));
                let v = map2(x, y, |x, y| {
                    let (x, y) = (f(x), f(y));
                    match opcode {
                        op::ADD => b(x + y),
                        op::MUL => b(x * y),
                        op::DIV => b(x / y),
                        op::MIN => b(x.min(y)),
                        op::MAX => b(x.max(y)),
                        op::EQ => flag(x == y),
                        op::NE => flag(x != y),
                        op::LT => flag(x < y),
                        _ => flag(x >= y),
                    }
                });
                m.write(&ops[0], v, sat);
            }
            op::MAD => {
                let (x, y, z) = (m.src(&ops[1], false), m.src(&ops[2], false), m.src(&ops[3], false));
                m.write(&ops[0], map3(x, y, z, |x, y, z| b(f(x) * f(y) + f(z))), sat);
            }
            op::DP2 | op::DP3 | op::DP4 => {
                let n = (opcode - op::DP2 + 2) as usize;
                let v = dot(m.srcf(&ops[1]), m.srcf(&ops[2]), n);
                m.write(&ops[0], [v; 4], sat);
            }
            op::FRC | op::EXP | op::LOG | op::RSQ | op::SQRT | op::RCP | op::ROUND_NE | op::ROUND_NI | op::ROUND_PI
            | op::ROUND_Z => {
                let v = map1(m.src(&ops[1], false), |x| {
                    let x = f(x);
                    b(match opcode {
                        op::FRC => x - x.floor(),
                        op::EXP => x.exp2(),
                        op::LOG => x.log2(),
                        op::RSQ => 1.0 / x.sqrt(),
                        op::SQRT => x.sqrt(),
                        op::RCP => 1.0 / x,
                        op::ROUND_NE => x.round_ties_even(),
                        op::ROUND_NI => x.floor(),
                        op::ROUND_PI => x.ceil(),
                        _ => x.trunc(),
                    })
                });
                m.write(&ops[0], v, sat);
            }
            // Differences with the neighbours' runs (coarse and fine
            // alike: each pixel's own row and column of its quad).
            op::DERIV_RTX | op::DERIV_RTY | op::DERIV_RTX_COARSE | op::DERIV_RTX_FINE | op::DERIV_RTY_COARSE
            | op::DERIV_RTY_FINE => {
                let value = m.srcf(&ops[1]);
                let (ddx, ddy) = m.inv.derivatives.at(value);
                let along_x = matches!(opcode, op::DERIV_RTX | op::DERIV_RTX_COARSE | op::DERIV_RTX_FINE);
                m.write(&ops[0], if along_x { ddx } else { ddy }.map(b), sat);
            }
            op::SINCOS => {
                let x = m.srcf(&ops[2]);
                m.write(&ops[0], x.map(|x| b(x.sin())), sat);
                m.write(&ops[1], x.map(|x| b(x.cos())), sat);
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
            // ── Integers and bits ──────────────────────────────────────
            op::IADD | op::AND | op::OR | op::XOR | op::ISHL | op::ISHR | op::USHR | op::IMIN | op::IMAX | op::UMIN
            | op::UMAX | op::IEQ | op::INE | op::ILT | op::IGE | op::ULT | op::UGE => {
                let (x, y) = (m.src(&ops[1], true), m.src(&ops[2], true));
                let v = map2(x, y, |x, y| match opcode {
                    op::IADD => x.wrapping_add(y),
                    op::AND => x & y,
                    op::OR => x | y,
                    op::XOR => x ^ y,
                    op::ISHL => x << (y & 31),
                    op::ISHR => ((x as i32) >> (y & 31)) as u32,
                    op::USHR => x >> (y & 31),
                    op::IMIN => (x as i32).min(y as i32) as u32,
                    op::IMAX => (x as i32).max(y as i32) as u32,
                    op::UMIN => x.min(y),
                    op::UMAX => x.max(y),
                    op::IEQ => flag(x == y),
                    op::INE => flag(x != y),
                    op::ILT => flag((x as i32) < y as i32),
                    op::IGE => flag(x as i32 >= y as i32),
                    op::ULT => flag(x < y),
                    _ => flag(x >= y),
                });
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
                let v = map1(m.src(&ops[1], true), |x| match opcode {
                    op::INEG => x.wrapping_neg(),
                    op::NOT => !x,
                    op::COUNTBITS => x.count_ones(),
                    op::FIRSTBIT_HI => if x == 0 { TRUE } else { x.leading_zeros() },
                    op::FIRSTBIT_LO => if x == 0 { TRUE } else { x.trailing_zeros() },
                    op::FIRSTBIT_SHI => {
                        let y = if (x as i32) < 0 { !x } else { x };
                        if y == 0 { TRUE } else { y.leading_zeros() }
                    }
                    _ => x.reverse_bits(),
                });
                m.write(&ops[0], v, false);
            }
            op::UBFE | op::IBFE => {
                let (w, o, x) = (m.src(&ops[1], true), m.src(&ops[2], true), m.src(&ops[3], true));
                m.write(&ops[0], map3(w, o, x, |w, o, x| bit_extract(w, o, x, opcode == op::IBFE)), false);
            }
            op::BFI => {
                let (w, o, x, base) = (m.src(&ops[1], true), m.src(&ops[2], true), m.src(&ops[3], true), m.src(&ops[4], true));
                let v: [u32; 4] = core::array::from_fn(|i| {
                    let (width, offset) = (w[i] & 31, o[i] & 31);
                    let mask = (((1u64 << width) - 1) << offset) as u32;
                    ((x[i] << offset) & mask) | (base[i] & !mask)
                });
                m.write(&ops[0], v, false);
            }
            // ── Conversions ───────────────────────────────────────────
            op::FTOI => {
                let v = m.srcf(&ops[1]).map(|x| (x as i32) as u32);
                m.write(&ops[0], v, false);
            }
            op::FTOU => {
                let v = m.srcf(&ops[1]).map(|x| x as u32);
                m.write(&ops[0], v, false);
            }
            op::ITOF => {
                let v = m.src(&ops[1], true).map(|x| b(x as i32 as f32));
                m.write(&ops[0], v, sat);
            }
            op::UTOF => {
                let v = m.src(&ops[1], true).map(|x| b(x as f32));
                m.write(&ops[0], v, sat);
            }
            op::F32TOF16 => {
                let v = m.srcf(&ops[1]).map(f32_to_f16);
                m.write(&ops[0], v, false);
            }
            op::F16TOF32 => {
                let v = m.src(&ops[1], true).map(|x| b(f16_to_f32(x & 0xFFFF)));
                m.write(&ops[0], v, sat);
            }
            // ── Flow ──────────────────────────────────────────────────
            op::IF => {
                if !m.test(&ops[0], ins.nonzero) {
                    pc = ins.target as usize;
                }
            }
            op::ELSE | op::ENDLOOP | op::BREAK | op::CONTINUE => pc = ins.target as usize,
            op::BREAKC | op::CONTINUEC => {
                if m.test(&ops[0], ins.nonzero) {
                    pc = ins.target as usize;
                }
            }
            op::SWITCH => {
                let value = m.src(&ops[0], true)[0];
                let table = &program.switches[ins.target as usize];
                pc = match table.cases.iter().find(|(v, _)| *v == value) {
                    Some((_, at)) => *at as usize,
                    None => table.default.unwrap_or(table.end) as usize,
                };
            }
            op::ENDIF | op::LOOP | op::CASE | op::DEFAULT | op::ENDSWITCH | op::NOP | op::LABEL => {}
            op::RET | op::RETC => {
                if opcode == op::RETC && !m.test(&ops[0], ins.nonzero) {
                    continue;
                }
                match m.inv.calls.pop() {
                    Some(back) => pc = back,
                    None => return Ok(()),
                }
            }
            op::CALL | op::CALLC => {
                let label = if opcode == op::CALLC {
                    if !m.test(&ops[0], ins.nonzero) {
                        continue;
                    }
                    &ops[1]
                } else {
                    &ops[0]
                };
                let at = program.labels.get(label.index[0] as usize).copied().unwrap_or(u32::MAX);
                if at == u32::MAX {
                    return Err(format!("DXBC: call to missing label {}", label.index[0]));
                }
                if m.inv.calls.len() >= 32 {
                    return Err("DXBC: calls nest too deep".into());
                }
                m.inv.calls.push(pc);
                pc = at as usize + 1;
            }
            op::DISCARD => {
                if m.test(&ops[0], ins.nonzero) {
                    m.inv.discarded = true;
                    return Ok(());
                }
            }
            // ── Resources ─────────────────────────────────────────────
            op::SAMPLE | op::SAMPLE_L | op::SAMPLE_B | op::SAMPLE_D | op::SAMPLE_C | op::SAMPLE_C_LZ => {
                let coord = m.srcf(&ops[1]);
                let (resource, sampler) = (&ops[2], &ops[3]);
                let extra = ops.get(4).map(|o| m.srcf(o)[0]).unwrap_or(0.0);
                let offset = ins.offset.map(i32::from);
                let implicit = |m: &mut Machine, bias: f32| {
                    let (ddx, ddy) = m.inv.derivatives.at(coord);
                    Lod::Gradient { ddx, ddy, bias }
                };
                let (lod, compare) = match opcode {
                    op::SAMPLE_L => (Lod::Level(extra), None),
                    op::SAMPLE_B => (implicit(&mut m, extra), None),
                    op::SAMPLE_C => (implicit(&mut m, 0.0), Some(extra)),
                    op::SAMPLE_C_LZ => (Lod::Level(0.0), Some(extra)),
                    op::SAMPLE_D => {
                        let ddx = ops.get(4).map(|o| m.srcf(o)).unwrap_or_default();
                        let ddy = ops.get(5).map(|o| m.srcf(o)).unwrap_or_default();
                        (Lod::Gradient { ddx, ddy, bias: 0.0 }, None)
                    }
                    _ => (implicit(&mut m, 0.0), None),
                };
                let texel = m.bindings.sample(resource.index[0], sampler.index[0], coord, lod, compare, offset);
                m.write(&ops[0], Machine::texel(resource, texel.map(b)), sat);
            }
            op::LD | op::LD_MS => {
                let coord = m.src(&ops[1], true).map(|x| x as i32);
                let resource = &ops[2];
                let texel = m.bindings.load(resource.index[0], coord, ins.offset.map(i32::from));
                m.write(&ops[0], Machine::texel(resource, texel), sat);
            }
            op::RESINFO => {
                let mip = m.src(&ops[1], true)[0];
                let resource = &ops[2];
                let info = m.bindings.resinfo(resource.index[0], mip);
                let v = match ins.return_type {
                    1 => [b(1.0 / info[0]), b(1.0 / info[1]), b(1.0 / info[2]), b(info[3])],
                    2 => info.map(|x| x as u32),
                    _ => info.map(b),
                };
                m.write(&ops[0], Machine::texel(resource, v), sat);
            }
            op::BUFINFO => {
                let width = m.bindings.resinfo(ops[1].index[0], 0)[0] as u32;
                m.write(&ops[0], [width; 4], false);
            }
            op::SAMPLE_INFO | op::LOD => m.write(&ops[0], [0; 4], false),
            // ── The geometry stage ────────────────────────────────────
            op::EMIT | op::EMITTHENCUT | op::CUT | op::EMIT_STREAM | op::CUT_STREAM | op::EMITTHENCUT_STREAM => {
                // Stream 0 only (rasterized); other streams' output is
                // dropped.
                let stream = if matches!(opcode, op::EMIT_STREAM | op::CUT_STREAM | op::EMITTHENCUT_STREAM) {
                    ops.first().map_or(0, |o| o.index[0])
                } else {
                    0
                };
                if stream != 0 {
                    continue;
                }
                if matches!(opcode, op::EMIT | op::EMITTHENCUT | op::EMIT_STREAM | op::EMITTHENCUT_STREAM) {
                    let emitted = m.inv.emitted.iter().filter(|v| v.is_some()).count();
                    if emitted < limit {
                        let vertex = m.inv.outputs.clone();
                        m.inv.emitted.push(Some(vertex));
                    }
                }
                if matches!(opcode, op::CUT | op::EMITTHENCUT | op::CUT_STREAM | op::EMITTHENCUT_STREAM) {
                    m.inv.emitted.push(None);
                }
            }
            // One sample per pixel: the attribute as interpolated.
            op::EVAL_SNAPPED | op::EVAL_SAMPLE_INDEX | op::EVAL_CENTROID => {
                let v = m.src(&ops[1], false);
                m.write(&ops[0], v, sat);
            }
            other => return Err(format!("DXBC: opcode {other} is not supported")),
        }
    }
    Ok(())
}
