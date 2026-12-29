//! Running a decoded program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{
    decode::{file, op, Access, Operand, Program},
    Bindings, Derivatives, Invocation, Lod, Shader,
};

/// Instructions one run may take before it is taken for a runaway loop.
pub const STEP_LIMIT: u32 = 4_000_000;

pub(super) const TRUE: u32 = 0xFFFF_FFFF;

pub(super) fn f(bits: u32) -> f32 {
    f32::from_bits(bits)
}

pub(super) fn b(value: f32) -> u32 {
    value.to_bits()
}

pub(super) fn flag(test: bool) -> u32 {
    if test { TRUE } else { 0 }
}

pub(super) fn saturate(bits: u32) -> u32 {
    let v = f(bits);
    // NaN becomes 0.
    b(if v > 0.0 { if v < 1.0 { v } else { 1.0 } } else { 0.0 })
}

/// A float as a half's bits (round to nearest even), in the low 16 bits.
pub fn f32_to_f16(value: f32) -> u32 {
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
pub fn f16_to_f32(half: u32) -> f32 {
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

pub(super) fn bit_extract(width: u32, offset: u32, value: u32, signed: bool) -> u32 {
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

/// The float instructions of two sources (add to ge), on one component.
#[inline(always)]
pub(super) fn float2(opcode: u16, x: u32, y: u32) -> u32 {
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
}

/// The float instructions of one source (frc to round_z), on one
/// component.
#[inline(always)]
pub(super) fn float1(opcode: u16, x: u32) -> u32 {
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
}

/// The integer and bit instructions of two sources (iadd to uge), on
/// one component.
#[inline(always)]
pub(super) fn int2(opcode: u16, x: u32, y: u32) -> u32 {
    match opcode {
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
    }
}

/// The integer and bit instructions of one source (ineg to bfrev), on
/// one component.
#[inline(always)]
pub(super) fn int1(opcode: u16, x: u32) -> u32 {
    match opcode {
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
    }
}

/// bfi on one component: `width` bits of `x` at `offset` into `base`.
#[inline(always)]
pub(super) fn bfi(width: u32, offset: u32, x: u32, base: u32) -> u32 {
    let (width, offset) = (width & 31, offset & 31);
    let mask = (((1u64 << width) - 1) << offset) as u32;
    ((x << offset) & mask) | (base & !mask)
}

struct Machine<'a> {
    program: &'a Program,
    stage: super::Stage,
    inv: &'a mut Invocation,
    bindings: &'a dyn Bindings,
    /// A compute shader's group-shared memory: a list of dwords per g#
    /// (as `Program::shared` declares them).
    shared: &'a mut [Vec<u32>],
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
            // A class instance's data: cb[this[0].x][this[0].y + 2].
            file::THIS_POINTER => self.bindings.interface(rel.index[0]).1[c],
            // System values: vOutputControlPointID, vThreadID, ...
            other => self.system_value(other).map_or(0, |v| v[c]),
        };
        o.index[dim].wrapping_add(value)
    }

    /// The registers with no index: system values of the hull, domain,
    /// geometry and compute stages.
    fn system_value(&self, file: u8) -> Option<[u32; 4]> {
        let three = |v: [u32; 3]| [v[0], v[1], v[2], 0];
        Some(match file {
            file::INPUT_PRIMITIVEID => [self.inv.primitive_id, 0, 0, 0],
            file::OUTPUT_CONTROL_POINT_ID => [self.inv.control_point, 0, 0, 0],
            file::INPUT_FORK_INSTANCE_ID | file::INPUT_JOIN_INSTANCE_ID | file::INPUT_GS_INSTANCE_ID => [self.inv.instance, 0, 0, 0],
            file::INPUT_DOMAIN_POINT => [b(self.inv.domain[0]), b(self.inv.domain[1]), b(self.inv.domain[2]), 0],
            file::INPUT_THREAD_ID => three(self.inv.thread),
            file::INPUT_THREAD_GROUP_ID => three(self.inv.group),
            file::INPUT_THREAD_ID_IN_GROUP => three(self.inv.group_thread),
            file::INPUT_THREAD_ID_IN_GROUP_FLATTENED => [self.inv.group_index, 0, 0, 0],
            file::INPUT_COVERAGE_MASK => [1, 0, 0, 0],
            _ => return None,
        })
    }

    /// An operand's register, before swizzle and modifiers.
    fn fetch(&self, o: &Operand) -> [u32; 4] {
        let last = o.dims.saturating_sub(1) as usize;
        match o.file {
            file::TEMP => self.inv.temps.get(self.relative_index(o, 0) as usize).copied().unwrap_or_default(),
            file::INPUT | file::INPUT_CONTROL_POINT if o.dims == 2 => {
                // A geometry shader's v[vertex][register], a hull or
                // domain shader's vicp[point][register].
                let index = self.relative_index(o, 0) as usize * self.inv.vertex_stride + self.relative_index(o, 1) as usize;
                self.inv.inputs.get(index).copied().unwrap_or_default()
            }
            file::INPUT => self.inv.inputs.get(self.relative_index(o, last) as usize).copied().unwrap_or_default(),
            file::OUTPUT_CONTROL_POINT => {
                let index = self.relative_index(o, 0) as usize * self.inv.control_point_stride + self.relative_index(o, 1) as usize;
                self.inv.control_points.get(index).copied().unwrap_or_default()
            }
            file::INPUT_PATCH_CONSTANT => {
                let index = self.relative_index(o, last) as usize;
                // A hull shader's join phase reads the patch constants its
                // fork phases wrote (its outputs).
                let from = if self.stage == super::Stage::Hull { &self.inv.outputs } else { &self.inv.patch };
                from.get(index).copied().unwrap_or_default()
            }
            file::OUTPUT => self.inv.outputs.get(self.relative_index(o, 0) as usize).copied().unwrap_or_default(),
            file::INDEXABLE_TEMP => self
                .inv
                .indexable
                .get(o.index[0] as usize)
                .and_then(|x| x.get(self.relative_index(o, 1) as usize))
                .copied()
                .unwrap_or_default(),
            file::IMMEDIATE32 | file::IMMEDIATE64 => o.value,
            file::CONSTANT_BUFFER => self.bindings.constant(self.relative_index(o, 0), self.relative_index(o, 1)),
            file::THIS_POINTER => self.bindings.interface(self.relative_index(o, 0)).1,
            file::IMMEDIATE_CONSTANT_BUFFER => {
                self.program.immediate.get(self.relative_index(o, 0) as usize).copied().unwrap_or_default()
            }
            other => self.system_value(other).unwrap_or_default(),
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

    /// A source of two doubles (.xy, .zw after the swizzle), with its
    /// modifiers applied to the doubles.
    fn srcd(&self, o: &Operand) -> [f64; 2] {
        let raw = self.fetch(o);
        let v = doubles(core::array::from_fn(|i| raw[o.swizzle[i] as usize & 3]));
        v.map(|x| {
            let x = if o.modifier & 2 != 0 { x.abs() } else { x };
            if o.modifier & 1 != 0 { -x } else { x }
        })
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

    fn access(&self, o: &Operand) -> Access {
        access(self.program, o)
    }

    /// A neighbour's run, recording its derivative points: a helper.
    fn helper(&self) -> bool {
        matches!(self.inv.derivatives, Derivatives::Record(_))
    }

    /// The g# operand's memory.
    fn shared_index(&self, o: &Operand) -> Option<usize> {
        self.program.shared.iter().position(|s| s.0 == o.index[0])
    }

    fn read_word(&self, o: &Operand, byte: u32) -> u32 {
        match o.file {
            file::UNORDERED_ACCESS_VIEW => self.bindings.word(true, o.index[0], byte),
            file::THREAD_GROUP_SHARED_MEMORY => self
                .shared_index(o)
                .and_then(|i| self.shared.get(i))
                .and_then(|memory| memory.get(byte as usize / 4))
                .copied()
                .unwrap_or(0),
            _ => self.bindings.word(false, o.index[0], byte),
        }
    }

    fn write_word(&mut self, o: &Operand, byte: u32, value: u32) {
        match o.file {
            file::UNORDERED_ACCESS_VIEW => self.bindings.set_word(o.index[0], byte, value),
            file::THREAD_GROUP_SHARED_MEMORY => {
                if let Some(word) = self.shared_index(o).and_then(|i| self.shared.get_mut(i)).and_then(|m| m.get_mut(byte as usize / 4)) {
                    *word = value;
                }
            }
            _ => {}
        }
    }

    /// Four dwords from a byte address, through the source's swizzle
    /// (ld_raw, ld_structured).
    fn load_words(&self, source: &Operand, byte: u32) -> [u32; 4] {
        let words: [u32; 4] = core::array::from_fn(|i| self.read_word(source, byte.wrapping_add(4 * i as u32)));
        Machine::texel(source, words)
    }

    /// The components of `value` the destination's mask names, to
    /// consecutive dwords (store_raw, store_structured).
    fn store_words(&mut self, target: &Operand, byte: u32, value: [u32; 4]) {
        for (c, v) in value.iter().enumerate() {
            if target.mask & (1 << c) != 0 {
                self.write_word(target, byte.wrapping_add(4 * c as u32), *v);
            }
        }
    }

    /// An atomic operation on a UAV or group-shared memory location:
    /// `change` maps its value to the new one; the old one is returned.
    fn atomic(&mut self, target: &Operand, address: [u32; 4], change: impl FnOnce(u32) -> u32) -> u32 {
        let access = self.access(target);
        if target.file == file::UNORDERED_ACCESS_VIEW && access == Access::Typed {
            let old = self.bindings.uav_load(target.index[0], address)[0];
            self.bindings.uav_store(target.index[0], address, [change(old), 0, 0, 0]);
            return old;
        }
        let byte = byte_address(access, address);
        let old = self.read_word(target, byte);
        self.write_word(target, byte, change(old));
        old
    }
}

/// How a UAV (u#), shader resource (t#) or group-shared memory (g#)
/// operand is addressed.
pub(super) fn access(program: &Program, o: &Operand) -> Access {
    let reg = o.index[0];
    match o.file {
        file::UNORDERED_ACCESS_VIEW => program.uavs.iter().find(|u| u.0 == reg).map_or(Access::Raw, |u| u.1),
        file::THREAD_GROUP_SHARED_MEMORY => program.shared.iter().find(|s| s.0 == reg).map_or(Access::Raw, |s| s.1),
        _ => match program.structured.iter().find(|s| s.0 == reg) {
            Some(&(_, 0)) => Access::Raw,
            Some(&(_, stride)) => Access::Structured(stride),
            None => Access::Typed,
        },
    }
}

/// A raw or structured access's byte address: x bytes, or structure x
/// and byte y of it.
pub(super) fn byte_address(access: Access, address: [u32; 4]) -> u32 {
    match access {
        Access::Structured(stride) => address[0].wrapping_mul(stride).wrapping_add(address[1]),
        _ => address[0],
    }
}

/// An atomic instruction's operation on a location's value `old`, with
/// its operand `x` (and `y`: a compare-exchange's value).
pub(super) fn atomic_op(opcode: u16, old: u32, x: u32, y: u32) -> u32 {
    match opcode {
        op::ATOMIC_AND | op::IMM_ATOMIC_AND => old & x,
        op::ATOMIC_OR | op::IMM_ATOMIC_OR => old | x,
        op::ATOMIC_XOR | op::IMM_ATOMIC_XOR => old ^ x,
        op::ATOMIC_IADD | op::IMM_ATOMIC_IADD => old.wrapping_add(x),
        op::ATOMIC_IMAX | op::IMM_ATOMIC_IMAX => (old as i32).max(x as i32) as u32,
        op::ATOMIC_IMIN | op::IMM_ATOMIC_IMIN => (old as i32).min(x as i32) as u32,
        op::ATOMIC_UMAX | op::IMM_ATOMIC_UMAX => old.max(x),
        op::ATOMIC_UMIN | op::IMM_ATOMIC_UMIN => old.min(x),
        op::IMM_ATOMIC_EXCH => x,
        // Compare (x) and store or exchange (y).
        _ => {
            if old == x {
                y
            } else {
                old
            }
        }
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

/// A register's two doubles: .xy and .zw, low dword first.
fn doubles(v: [u32; 4]) -> [f64; 2] {
    [f64::from_bits(u64::from(v[0]) | u64::from(v[1]) << 32), f64::from_bits(u64::from(v[2]) | u64::from(v[3]) << 32)]
}

/// Two doubles as a register's four dwords, clamped to [0, 1] (NaN to
/// 0) for _sat.
fn double_bits(v: [f64; 2], sat: bool) -> [u32; 4] {
    let v = if sat { v.map(|x| if x > 0.0 { x.min(1.0) } else { 0.0 }) } else { v };
    let (a, c) = (v[0].to_bits(), v[1].to_bits());
    [a as u32, (a >> 32) as u32, c as u32, (c >> 32) as u32]
}

/// Two 32-bit results to the components `mask` writes, the first
/// written taking the first.
fn spread(mask: u8, v: [u32; 2]) -> [u32; 4] {
    let mut out = [0; 4];
    let mut next = 0;
    for (c, slot) in out.iter_mut().enumerate() {
        if mask & (1 << c) != 0 {
            *slot = v[next.min(1)];
            next += 1;
        }
    }
    out
}

pub(super) fn dot(a: [f32; 4], c: [f32; 4], n: usize) -> u32 {
    let mut sum = 0.0f32;
    for i in 0..n {
        sum += a[i] * c[i];
    }
    b(sum)
}

/// How a run stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Run {
    /// At the end (ret, or the end of a hull shader phase).
    Done,
    /// At a barrier of its thread group (sync with threads in group):
    /// `resume` from this instruction once every thread got there.
    Barrier(usize),
}

/// Run `shader` once over `invocation` (outputs zeroed first, and the
/// discard and depth results reset). A barrier does not stop it.
pub fn execute(shader: &Shader, invocation: &mut Invocation, bindings: &dyn Bindings) -> Result<(), String> {
    let mut pc = 0;
    let mut fresh = true;
    loop {
        match run(shader, &shader.program, invocation, bindings, pc, fresh, &mut [])? {
            Run::Done => return Ok(()),
            Run::Barrier(at) => {
                pc = at;
                fresh = false;
            }
        }
    }
}

/// Run `shader` from instruction `from`: a fresh run (`fresh`: outputs
/// zeroed, results reset) or one going on after a barrier. A hull
/// shader's phase starts at its `Phase::start` and ends at the next
/// phase. `shared` is a compute shader's group-shared memory, one list
/// of dwords per `Program::shared` declaration.
pub fn resume(shader: &Shader, invocation: &mut Invocation, bindings: &dyn Bindings, from: usize, fresh: bool, shared: &mut [Vec<u32>]) -> Result<Run, String> {
    run(shader, &shader.program, invocation, bindings, from, fresh, shared)
}

/// Run a pixel shader for a neighbour of the pixel, whose run only
/// records its derivative points (`Invocation::record_derivatives`):
/// through its helper program (see `helper`) when it has one. The values
/// recorded are the same as the whole program's.
pub fn execute_helper(shader: &Shader, invocation: &mut Invocation, bindings: &dyn Bindings) -> Result<(), String> {
    let program = shader.helper.as_ref().unwrap_or(&shader.program);
    run(shader, program, invocation, bindings, 0, true, &mut []).map(|_| ())
}

fn run(shader: &Shader, program: &Program, invocation: &mut Invocation, bindings: &dyn Bindings, from: usize, fresh: bool, shared: &mut [Vec<u32>]) -> Result<Run, String> {
    if fresh {
        invocation.discarded = false;
        invocation.depth = None;
        invocation.calls.clear();
        invocation.emitted.clear();
        invocation.streams.clear();
        match &mut invocation.derivatives {
            Derivatives::Record(values) => values.clear(),
            Derivatives::Use { at, .. } => *at = 0,
            Derivatives::Off => {}
        }
        if !invocation.keep_outputs {
            for o in invocation.outputs.iter_mut() {
                *o = [0; 4];
            }
        }
    }
    let limit = if shader.stage == super::Stage::Geometry { shader.max_output_vertices().clamp(1, 1024) as usize } else { 0 };
    let step_limit = invocation.step_limit;
    let mut m = Machine { program, stage: shader.stage, inv: invocation, bindings, shared };
    let mut pc = from;
    let mut steps = 0u32;
    while pc < program.instructions.len() {
        steps += 1;
        if steps > step_limit {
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
                let v = map2(x, y, |x, y| float2(opcode, x, y));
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
                let v = map1(m.src(&ops[1], false), |x| float1(opcode, x));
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
                let v: [u32; 4] = core::array::from_fn(|i| bfi(w[i], o[i], x[i], base[i]));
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
            // ── Doubles: .xy and .zw ──────────────────────────────────
            op::DADD | op::DMUL | op::DMAX | op::DMIN | op::DDIV => {
                let (x, y) = (m.srcd(&ops[1]), m.srcd(&ops[2]));
                let v: [f64; 2] = core::array::from_fn(|i| match opcode {
                    op::DADD => x[i] + y[i],
                    op::DMUL => x[i] * y[i],
                    op::DMAX => x[i].max(y[i]),
                    op::DMIN => x[i].min(y[i]),
                    _ => x[i] / y[i],
                });
                m.write(&ops[0], double_bits(v, sat), false);
            }
            op::DFMA => {
                let (x, y, z) = (m.srcd(&ops[1]), m.srcd(&ops[2]), m.srcd(&ops[3]));
                m.write(&ops[0], double_bits(core::array::from_fn(|i| x[i].mul_add(y[i], z[i])), sat), false);
            }
            op::DMOV | op::DRCP => {
                let x = m.srcd(&ops[1]);
                let v = if opcode == op::DRCP { x.map(|x| 1.0 / x) } else { x };
                m.write(&ops[0], double_bits(v, sat), false);
            }
            op::DMOVC => {
                // A 32-bit condition per double: its components x, y.
                let c = m.src(&ops[1], true);
                let (x, y) = (m.srcd(&ops[2]), m.srcd(&ops[3]));
                let v: [f64; 2] = core::array::from_fn(|i| if c[2 * i] != 0 { x[i] } else { y[i] });
                m.write(&ops[0], double_bits(v, sat), false);
            }
            // Double in, 32 bits out: the destination's first written
            // component takes the first double, its second the second.
            op::DEQ | op::DGE | op::DLT | op::DNE => {
                let (x, y) = (m.srcd(&ops[1]), m.srcd(&ops[2]));
                let v: [u32; 2] = core::array::from_fn(|i| {
                    flag(match opcode {
                        op::DEQ => x[i] == y[i],
                        op::DGE => x[i] >= y[i],
                        op::DLT => x[i] < y[i],
                        _ => x[i] != y[i],
                    })
                });
                m.write(&ops[0], spread(ops[0].mask, v), false);
            }
            op::DTOF | op::DTOI | op::DTOU => {
                let x = m.srcd(&ops[1]);
                let v: [u32; 2] = x.map(|x| match opcode {
                    op::DTOF => b(x as f32),
                    op::DTOI => (x as i32) as u32,
                    _ => x as u32,
                });
                m.write(&ops[0], spread(ops[0].mask, v), opcode == op::DTOF && sat);
            }
            // 32 bits in, double out: the first double written takes the
            // source's first component, the second its second.
            op::FTOD | op::ITOD | op::UTOD => {
                let x = m.src(&ops[1], opcode != op::FTOD);
                let mut v = [0.0f64; 2];
                let mut next = 0;
                for (i, slot) in v.iter_mut().enumerate() {
                    if ops[0].mask & (3 << (2 * i)) != 0 {
                        *slot = match opcode {
                            op::FTOD => f64::from(f(x[next])),
                            op::ITOD => f64::from(x[next] as i32),
                            _ => f64::from(x[next]),
                        };
                        next += 1;
                    }
                }
                m.write(&ops[0], double_bits(v, false), false);
            }
            // Masked sum of absolute differences of the bytes: a
            // reference byte of 0 is left out.
            op::MSAD => {
                let (r, s, a) = (m.src(&ops[1], true), m.src(&ops[2], true), m.src(&ops[3], true));
                let v = map3(r, s, a, |r, s, a| {
                    (0..4).fold(a, |sum, k| {
                        let (rb, sb) = ((r >> (8 * k)) & 0xFF, (s >> (8 * k)) & 0xFF);
                        if rb == 0 { sum } else { sum.wrapping_add(rb.abs_diff(sb)) }
                    })
                });
                m.write(&ops[0], v, false);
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
                    None => return Ok(Run::Done),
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
            op::INTERFACE_CALL => {
                // fcall fp#[array index][site]: the function table of the
                // class instance in the slot (one the interface allows,
                // else nothing is called), its body for the call site.
                let site = ops[0].value[0];
                let fp = &ops[1];
                let slot = fp.index[0].wrapping_add(if fp.dims > 1 { m.relative_index(fp, 1) } else { 0 });
                let Some(interface) = program.interfaces.iter().find(|i| (i.slot..i.slot + i.array).contains(&fp.index[0])) else {
                    return Err(format!("DXBC: fcall of undeclared interface fp{}", fp.index[0]));
                };
                let (table, _) = m.bindings.interface(slot);
                if !interface.tables.contains(&table) {
                    continue;
                }
                let body = program.function_tables.get(table as usize).and_then(|t| t.get(site as usize)).copied();
                let at = body.and_then(|b| program.function_bodies.get(b as usize)).copied().unwrap_or(u32::MAX);
                if at == u32::MAX {
                    return Err(format!("DXBC: fcall of a missing body (table {table}, site {site})"));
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
                    return Ok(Run::Done);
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
                    op::SAMPLE_L => (Lod::Level(extra), ops.get(5).map(|o| m.srcf(o)[0])),
                    op::SAMPLE_B => (implicit(&mut m, extra), ops.get(5).map(|o| m.srcf(o)[0])),
                    op::SAMPLE_C => (implicit(&mut m, 0.0), Some(extra)),
                    op::SAMPLE_C_LZ => (Lod::Level(0.0), Some(extra)),
                    op::SAMPLE_D => {
                        let ddx = ops.get(4).map(|o| m.srcf(o)).unwrap_or_default();
                        let ddy = ops.get(5).map(|o| m.srcf(o)).unwrap_or_default();
                        (Lod::Gradient { ddx, ddy, bias: 0.0 }, ops.get(6).map(|o| m.srcf(o)[0]))
                    }
                    _ => (implicit(&mut m, 0.0), None),
                };
                let texel = m.bindings.sample(m.relative_index(resource, 0), m.relative_index(sampler, 0), coord, lod, compare, offset);
                m.write(&ops[0], Machine::texel(resource, texel.map(b)), sat);
            }
            op::GATHER4 | op::GATHER4_C | op::GATHER4_PO | op::GATHER4_PO_C => {
                let coord = m.srcf(&ops[1]);
                // The _po forms' offsets come from a register (six bits
                // each, -32 to 31), the others' from the instruction.
                let programmable = matches!(opcode, op::GATHER4_PO | op::GATHER4_PO_C);
                let (offset, rest) = if programmable {
                    let o = m.src(&ops[2], true);
                    (core::array::from_fn(|i| if i < 2 { ((o[i] << 26) as i32) >> 26 } else { 0 }), &ops[3..])
                } else {
                    (ins.offset.map(i32::from), &ops[2..])
                };
                let (resource, sampler) = (&rest[0], &rest[1]);
                let compare = rest.get(2).map(|o| m.srcf(o)[0]);
                // The sampler's swizzle picks the channel (red for the
                // comparisons).
                let channel = if compare.is_some() { 0 } else { u32::from(sampler.swizzle[0] & 3) };
                let texels = m.bindings.gather(m.relative_index(resource, 0), m.relative_index(sampler, 0), coord, channel, compare, offset);
                m.write(&ops[0], Machine::texel(resource, texels.map(b)), sat);
            }
            op::LD | op::LD_MS => {
                let coord = m.src(&ops[1], true).map(|x| x as i32);
                let resource = &ops[2];
                let texel = m.bindings.load(m.relative_index(resource, 0), coord, ins.offset.map(i32::from));
                m.write(&ops[0], Machine::texel(resource, texel), sat);
            }
            op::RESINFO => {
                let mip = m.src(&ops[1], true)[0];
                let resource = &ops[2];
                let info = if resource.file == file::UNORDERED_ACCESS_VIEW {
                    m.bindings.uav_info(resource.index[0], mip)
                } else {
                    m.bindings.resinfo(resource.index[0], mip)
                };
                let v = match ins.return_type {
                    1 => [b(1.0 / info[0]), b(1.0 / info[1]), b(1.0 / info[2]), b(info[3])],
                    2 => info.map(|x| x as u32),
                    _ => info.map(b),
                };
                m.write(&ops[0], Machine::texel(resource, v), sat);
            }
            op::BUFINFO => {
                let info = if ops[1].file == file::UNORDERED_ACCESS_VIEW {
                    m.bindings.uav_info(ops[1].index[0], 0)
                } else {
                    m.bindings.resinfo(ops[1].index[0], 0)
                };
                m.write(&ops[0], [info[0] as u32; 4], false);
            }
            op::SAMPLE_INFO | op::LOD => m.write(&ops[0], [0; 4], false),
            // ── The geometry stage ────────────────────────────────────
            op::EMIT | op::EMITTHENCUT | op::CUT | op::EMIT_STREAM | op::CUT_STREAM | op::EMITTHENCUT_STREAM => {
                let stream = if matches!(opcode, op::EMIT_STREAM | op::CUT_STREAM | op::EMITTHENCUT_STREAM) {
                    ops.first().map_or(0, |o| o.index[0])
                } else {
                    0
                };
                if matches!(opcode, op::EMIT | op::EMITTHENCUT | op::EMIT_STREAM | op::EMITTHENCUT_STREAM) {
                    // The most vertices declared, all streams together.
                    let emitted = m.inv.emitted.iter().filter(|v| v.is_some()).count();
                    if emitted < limit {
                        let vertex = m.inv.outputs.clone();
                        m.inv.emitted.push(Some(vertex));
                        m.inv.streams.push(stream);
                    }
                }
                if matches!(opcode, op::CUT | op::EMITTHENCUT | op::CUT_STREAM | op::EMITTHENCUT_STREAM) {
                    m.inv.emitted.push(None);
                    m.inv.streams.push(stream);
                }
            }
            // ── UAVs, group-shared memory, barriers ───────────────────
            op::LD_UAV_TYPED => {
                let address = m.src(&ops[1], true);
                let v = m.bindings.uav_load(ops[2].index[0], address);
                m.write(&ops[0], Machine::texel(&ops[2], v), false);
            }
            // A neighbour's run (a helper, recording its derivative
            // points) writes no UAV: D3D11's helper invocations have no
            // side effects (#322).
            op::STORE_UAV_TYPED => {
                if !m.helper() {
                    let (address, value) = (m.src(&ops[1], true), m.src(&ops[2], false));
                    m.bindings.uav_store(ops[0].index[0], address, value);
                }
            }
            op::LD_RAW | op::LD_STRUCTURED => {
                let (address, source) = if opcode == op::LD_RAW {
                    ([m.src(&ops[1], true)[0], 0, 0, 0], &ops[2])
                } else {
                    ([m.src(&ops[1], true)[0], m.src(&ops[2], true)[0], 0, 0], &ops[3])
                };
                let byte = byte_address(m.access(source), address);
                let v = m.load_words(source, byte);
                m.write(&ops[0], v, false);
            }
            op::STORE_RAW | op::STORE_STRUCTURED => {
                let (address, value) = if opcode == op::STORE_RAW {
                    ([m.src(&ops[1], true)[0], 0, 0, 0], m.src(&ops[2], false))
                } else {
                    ([m.src(&ops[1], true)[0], m.src(&ops[2], true)[0], 0, 0], m.src(&ops[3], false))
                };
                let target = ops[0];
                if !(m.helper() && target.file == file::UNORDERED_ACCESS_VIEW) {
                    let byte = byte_address(m.access(&target), address);
                    m.store_words(&target, byte, value);
                }
            }
            op::ATOMIC_AND..=op::ATOMIC_UMIN => {
                let target = ops[0];
                let address = m.src(&ops[1], true);
                let x = m.src(&ops[2], true)[0];
                let y = ops.get(3).map_or(0, |o| m.src(o, true)[0]);
                if !(m.helper() && target.file == file::UNORDERED_ACCESS_VIEW) {
                    m.atomic(&target, address, |old| atomic_op(opcode, old, x, y));
                }
            }
            op::IMM_ATOMIC_ALLOC | op::IMM_ATOMIC_CONSUME => {
                let v = if m.helper() { 0 } else { m.bindings.counter(ops[1].index[0], opcode == op::IMM_ATOMIC_ALLOC) };
                m.write(&ops[0], [v; 4], false);
            }
            op::IMM_ATOMIC_IADD..=op::IMM_ATOMIC_UMIN => {
                let target = ops[1];
                let address = m.src(&ops[2], true);
                let x = m.src(&ops[3], true)[0];
                let y = ops.get(4).map_or(0, |o| m.src(o, true)[0]);
                // A helper's result is undefined: 0.
                let old = if m.helper() && target.file == file::UNORDERED_ACCESS_VIEW {
                    0
                } else {
                    m.atomic(&target, address, |old| atomic_op(opcode, old, x, y))
                };
                m.write(&ops[0], [old; 4], false);
            }
            op::SYNC => {
                // Threads in group: wait for the others here.
                if ins.return_type & 1 != 0 {
                    return Ok(Run::Barrier(pc));
                }
            }
            // The next hull shader phase: this one is over.
            op::HS_DECLS..=op::HS_JOIN_PHASE => return Ok(Run::Done),
            // One sample per pixel: the attribute as interpolated.
            op::EVAL_SNAPPED | op::EVAL_SAMPLE_INDEX | op::EVAL_CENTROID => {
                let v = m.src(&ops[1], false);
                m.write(&ops[0], v, sat);
            }
            other => return Err(format!("DXBC: opcode {other} is not supported")),
        }
    }
    Ok(Run::Done)
}
