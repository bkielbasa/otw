//! The MMX, SSE and SSE2 opcodes (`0F 10`-`FE`, `0F AE /0-3`): operands,
//! moves, shuffles, the floating-point and integer forms; the SSE3 ones
//! and the three-byte maps go on to `sse3`, `map38` and `map3a` (#1330).
//!
//! The mandatory prefix is the last F2/F3, else 66. A 128-bit memory
//! operand of a packed instruction must be 16-byte aligned (`#GP`), but
//! for the unaligned moves; scalar operands may be anywhere. An MMX
//! instruction first raises a pending unmasked x87 exception (`#MF`),
//! then puts the x87 into MMX mode (TOP 0, every register in use);
//! `emms` empties them. XMM register numbers are not cut to 3 bits
//! (REX, #1322); MMX ones are.

use super::simd_int as si;
use super::softfloat::Order;
use super::sse_float::{Lane, Mx};
use crate::decode::{Exec, Loc};
use crate::memory::Memory;
use crate::state::{flags as ef, reg, Exit, Seg, Size};

/// A mandatory prefix.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum P {
    None,
    X66,
    F3,
    F2,
}

/// Four single lanes through `f`.
#[inline(always)]
fn ps(a: u128, b: u128, mut f: impl FnMut(u32, u32) -> u32) -> u128 {
    let mut r = 0u128;
    for i in 0..4 {
        r |= (f((a >> (32 * i)) as u32, (b >> (32 * i)) as u32) as u128) << (32 * i);
    }
    r
}

/// Two double lanes through `f`.
#[inline(always)]
fn pd(a: u128, b: u128, mut f: impl FnMut(u64, u64) -> u64) -> u128 {
    f(a as u64, b as u64) as u128 | (f((a >> 64) as u64, (b >> 64) as u64) as u128) << 64
}

#[inline(always)]
pub(super) fn low32(v: u128, x: u32) -> u128 {
    (v & !0xFFFF_FFFF) | x as u128
}

#[inline(always)]
pub(super) fn low64(v: u128, x: u64) -> u128 {
    (v & !(u64::MAX as u128)) | x as u128
}

/// One float lane of an arithmetic form (`51`, `58`-`5F`, `C2`).
#[inline(always)]
fn lane_op<T: Lane>(mx: &mut Mx, op: u8, imm: u8, a: T, b: T) -> T {
    match op {
        0x51 => mx.sqrt(b),
        0xC2 => {
            if mx.cmp(imm, a, b) {
                T::ONES
            } else {
                T::ZERO
            }
        }
        _ => mx.arith(op, a, b),
    }
}

impl<M: Memory> Exec<'_, M> {
    pub(super) fn prefix(&self) -> P {
        match self.i.rep {
            0xF3 => P::F3,
            0xF2 => P::F2,
            _ if self.i.prefix66 => P::X66,
            _ => P::None,
        }
    }

    #[inline(always)]
    pub(super) fn xmm(&self, r: u8) -> u128 {
        self.cpu.ext.xmm[r as usize]
    }

    #[inline(always)]
    pub(super) fn set_xmm(&mut self, r: u8, v: u128) {
        self.cpu.ext.xmm[r as usize] = v;
    }

    /// A 128-bit operand (`aligned`: `#GP` unless 16-byte aligned).
    #[inline(always)]
    pub(super) fn read128(&mut self, loc: Loc, aligned: bool) -> Result<u128, Exit> {
        match loc {
            Loc::Reg(r) => Ok(self.xmm(r)),
            Loc::Mem(at) => {
                if aligned && at & 15 != 0 {
                    return Err(Exit::GeneralProtection);
                }
                let mut b = [0u8; 16];
                self.ext_read(at, &mut b)?;
                Ok(u128::from_le_bytes(b))
            }
        }
    }

    pub(super) fn write128(&mut self, loc: Loc, v: u128, aligned: bool) -> Result<(), Exit> {
        match loc {
            Loc::Reg(r) => {
                self.set_xmm(r, v);
                Ok(())
            }
            Loc::Mem(at) => {
                if aligned && at & 15 != 0 {
                    return Err(Exit::GeneralProtection);
                }
                self.ext_write(at, &v.to_le_bytes())?;
                Ok(())
            }
        }
    }

    /// The low 32 or 64 bits of an XMM operand, or memory of that size.
    #[inline(always)]
    pub(super) fn read_low(&mut self, loc: Loc, size: Size) -> Result<u64, Exit> {
        match loc {
            Loc::Reg(r) => Ok(self.xmm(r) as u64 & size.mask()),
            Loc::Mem(at) => self.load(at, size),
        }
    }

    /// An MMX operand: a register or 64 bits of memory.
    #[inline(always)]
    pub(super) fn read_mm(&mut self, loc: Loc) -> Result<u64, Exit> {
        match loc {
            Loc::Reg(r) => Ok(self.cpu.ext.fpu.mm(r)),
            Loc::Mem(at) => self.load(at, Size::Q),
        }
    }

    /// Puts the x87 into MMX mode (after the instruction's checks).
    #[inline(always)]
    pub(super) fn mmx_mode(&mut self) {
        let f = &mut self.cpu.ext.fpu;
        f.top = 0;
        f.valid = 0xFF;
    }

    /// Writes an MMX register (MMX mode).
    #[inline(always)]
    pub(super) fn write_mm(&mut self, r: u8, v: u64) {
        self.mmx_mode();
        self.cpu.ext.fpu.set_mm(r, v);
    }

    /// Sets MXCSR's flags from a computation; `#XM` when one is unmasked
    /// (before computing: only those before computing are set).
    pub(super) fn sse_commit(&mut self, mx: &Mx) -> Result<(), Exit> {
        let unmasked = !mx.masks & 0x3F;
        if mx.pre & unmasked != 0 {
            self.cpu.ext.mxcsr |= mx.pre as u32;
            return Err(Exit::SimdFloatingPoint);
        }
        let all = mx.pre | mx.post;
        self.cpu.ext.mxcsr |= all as u32;
        if all & unmasked != 0 {
            return Err(Exit::SimdFloatingPoint);
        }
        Ok(())
    }

    /// A two-byte MMX/SSE/SSE2 opcode (and `0F AE`'s memory forms but
    /// `clflush`).
    pub(crate) fn simd(&mut self, op: u8) -> Result<(), Exit> {
        let p = self.prefix();
        match op {
            // The three-byte maps: SSSE3, SSE4.1, SSE4.2 (#1330).
            0x38 => self.map38(),
            0x3A => self.map3a(),
            // SSE3 (#1330).
            0x12 | 0x16 if p == P::F3 || (op == 0x12 && p == P::F2) => self.sse3(op, p),
            0x7C | 0x7D | 0xD0 if p == P::X66 || p == P::F2 => self.sse3(op, p),
            0xF0 if p == P::F2 => self.sse3(op, p),
            0xAE => self.group15_simd(p),
            0x10..=0x17 | 0x28 | 0x29 | 0x2B | 0x50 | 0x54..=0x57 | 0xC6 => self.sse_move(op, p),
            0x2A | 0x2C..=0x2F | 0x5A | 0x5B | 0xE6 => self.sse_convert(op, p),
            0x51..=0x53 | 0x58 | 0x59 | 0x5C..=0x5F | 0xC2 => self.sse_arith(op, p),
            0xC3 if p == P::None => {
                let at = self.modrm_mem()?;
                let size = self.gpr_size();
                let v = self.reg(self.modrm_reg(), size);
                self.store(at, size, v)
            }
            0x60..=0x77 | 0x7E | 0x7F | 0xC4 | 0xC5 | 0xD1..=0xFE => self.simd_int(op, p),
            _ => Err(Exit::InvalidOpcode),
        }
    }

    /// `0F AE` with memory: fxsave, fxrstor, ldmxcsr, stmxcsr.
    fn group15_simd(&mut self, p: P) -> Result<(), Exit> {
        let at = self.modrm_mem()?;
        let r = self.reg_field();
        if p == P::F2 || p == P::F3 || r > 3 {
            return Err(Exit::InvalidOpcode);
        }
        match r {
            0 => self.fxsave(at),
            1 => self.fxrstor(at),
            2 => {
                let v = self.load(at, Size::D)? as u32;
                if v & !super::mxcsr::WRITABLE != 0 {
                    return Err(Exit::GeneralProtection);
                }
                self.cpu.ext.mxcsr = v;
                Ok(())
            }
            _ => {
                let v = self.cpu.ext.mxcsr as u64;
                self.store(at, Size::D, v)
            }
        }
    }

    fn sse_move(&mut self, op: u8, p: P) -> Result<(), Exit> {
        let loc = self.modrm()?;
        let d = self.modrm_reg();
        let scalar = p == P::F3 || p == P::F2;
        if scalar && op != 0x10 && op != 0x11 {
            return Err(Exit::InvalidOpcode);
        }
        match (op, loc) {
            (0x10, _) => {
                let v = match (p, loc) {
                    (P::F3, Loc::Reg(r)) => low32(self.xmm(d), self.xmm(r) as u32),
                    (P::F2, Loc::Reg(r)) => low64(self.xmm(d), self.xmm(r) as u64),
                    (P::F3, Loc::Mem(at)) => self.load(at, Size::D)? as u128,
                    (P::F2, Loc::Mem(at)) => self.load(at, Size::Q)? as u128,
                    _ => self.read128(loc, false)?,
                };
                self.set_xmm(d, v);
                Ok(())
            }
            (0x11, _) => {
                let v = self.xmm(d);
                match (p, loc) {
                    (P::F3, Loc::Reg(r)) => self.set_xmm(r, low32(self.xmm(r), v as u32)),
                    (P::F2, Loc::Reg(r)) => self.set_xmm(r, low64(self.xmm(r), v as u64)),
                    (P::F3, Loc::Mem(at)) => self.store(at, Size::D, v as u32 as u64)?,
                    (P::F2, Loc::Mem(at)) => self.store(at, Size::Q, v as u64)?,
                    _ => self.write128(loc, v, false)?,
                }
                Ok(())
            }
            (0x12, Loc::Reg(r)) if p == P::None => {
                let v = low64(self.xmm(d), (self.xmm(r) >> 64) as u64);
                self.set_xmm(d, v);
                Ok(())
            }
            (0x16, Loc::Reg(r)) if p == P::None => {
                let v = (self.xmm(d) & u64::MAX as u128) | self.xmm(r) << 64;
                self.set_xmm(d, v);
                Ok(())
            }
            (0x12 | 0x16, Loc::Mem(at)) => {
                let m = self.load(at, Size::Q)?;
                let old = self.xmm(d);
                let v = if op == 0x12 { low64(old, m) } else { (old & u64::MAX as u128) | (m as u128) << 64 };
                self.set_xmm(d, v);
                Ok(())
            }
            (0x13 | 0x17, Loc::Mem(at)) => {
                let v = self.xmm(d);
                let half = if op == 0x13 { v as u64 } else { (v >> 64) as u64 };
                self.store(at, Size::Q, half)
            }
            (0x14 | 0x15, _) => {
                let b = self.read128(loc, true)?;
                let lane = if p == P::X66 { 64 } else { 32 };
                let v = si::unpack(self.xmm(d), b, lane, 128, op == 0x15);
                self.set_xmm(d, v);
                Ok(())
            }
            (0x28, _) => {
                let v = self.read128(loc, true)?;
                self.set_xmm(d, v);
                Ok(())
            }
            (0x29, _) | (0x2B, Loc::Mem(_)) => self.write128(loc, self.xmm(d), true),
            (0x50, Loc::Reg(r)) => {
                let v = self.xmm(r);
                let m = if p == P::X66 { ((v >> 63) & 1) | ((v >> 126) & 2) } else { (0..4).fold(0, |m, i| m | ((v >> (32 * i + 31)) & 1) << i) };
                self.set_reg(d, self.gpr_size(), m as u64);
                Ok(())
            }
            (0x54..=0x57, _) => {
                let b = self.read128(loc, true)?;
                let a = self.xmm(d);
                let v = match op {
                    0x54 => a & b,
                    0x55 => !a & b,
                    0x56 => a | b,
                    _ => a ^ b,
                };
                self.set_xmm(d, v);
                Ok(())
            }
            (0xC6, _) => {
                let imm = self.imm8()? as u32;
                let b = self.read128(loc, true)?;
                let a = self.xmm(d);
                let v = if p == P::X66 {
                    let pick = |x: u128, i: u32| (x >> (64 * i)) as u64 as u128;
                    pick(a, imm & 1) | pick(b, (imm >> 1) & 1) << 64
                } else {
                    let pick = |x: u128, i: u32| (x >> (32 * (i & 3))) as u32 as u128;
                    pick(a, imm) | pick(a, imm >> 2) << 32 | pick(b, imm >> 4) << 64 | pick(b, imm >> 6) << 96
                };
                self.set_xmm(d, v);
                Ok(())
            }
            _ => Err(Exit::InvalidOpcode),
        }
    }

    fn sse_arith(&mut self, op: u8, p: P) -> Result<(), Exit> {
        if (op == 0x52 || op == 0x53) && (p == P::X66 || p == P::F2) {
            return Err(Exit::InvalidOpcode);
        }
        let loc = self.modrm()?;
        let imm = if op == 0xC2 { self.imm8()? as u8 } else { 0 };
        let d = self.modrm_reg();
        let a = self.xmm(d);
        let mut mx = Mx::new(self.cpu.ext.mxcsr);
        let v = match p {
            P::None => {
                let b = self.read128(loc, true)?;
                if op == 0x52 || op == 0x53 {
                    ps(a, b, |_, y| mx.reciprocal(y, op == 0x52))
                } else {
                    ps(a, b, |x, y| lane_op(&mut mx, op, imm, x, y))
                }
            }
            P::X66 => {
                let b = self.read128(loc, true)?;
                pd(a, b, |x, y| lane_op(&mut mx, op, imm, x, y))
            }
            P::F3 => {
                let b = self.read_low(loc, Size::D)? as u32;
                let r = if op == 0x52 || op == 0x53 { mx.reciprocal(b, op == 0x52) } else { lane_op(&mut mx, op, imm, a as u32, b) };
                low32(a, r)
            }
            P::F2 => {
                let b = self.read_low(loc, Size::Q)?;
                low64(a, lane_op(&mut mx, op, imm, a as u64, b))
            }
        };
        self.sse_commit(&mx)?;
        self.set_xmm(d, v);
        Ok(())
    }

    fn sse_convert(&mut self, op: u8, p: P) -> Result<(), Exit> {
        let mmx = match (op, p) {
            (0x2A, P::None | P::X66) => self.peek(0)? >= 0xC0,
            (0x2C | 0x2D, P::None | P::X66) => true,
            _ => false,
        };
        if mmx {
            self.fwait()?;
        }
        let loc = self.modrm()?;
        let d = self.modrm_reg();
        let a = self.xmm(d);
        let mut mx = Mx::new(self.cpu.ext.mxcsr);
        let gpr = self.gpr_size();
        let trunc = op == 0x2C;
        match (op, p) {
            (0x2A, P::None | P::X66) => {
                let src = self.read_mm(loc)?;
                let (lo, hi) = (src as u32 as i32 as i64, (src >> 32) as u32 as i32 as i64);
                let v = if p == P::None {
                    let x: u32 = mx.from_int(lo);
                    let y: u32 = mx.from_int(hi);
                    (a & !(u64::MAX as u128)) | x as u128 | (y as u128) << 32
                } else {
                    let x: u64 = mx.from_int(lo);
                    let y: u64 = mx.from_int(hi);
                    x as u128 | (y as u128) << 64
                };
                self.sse_commit(&mx)?;
                if mmx {
                    self.mmx_mode();
                }
                self.set_xmm(d, v);
            }
            (0x2A, _) => {
                let src = self.get(loc, gpr)?;
                let n = gpr.sext(src) as i64;
                let v = if p == P::F3 { low32(a, mx.from_int::<u32>(n)) } else { low64(a, mx.from_int::<u64>(n)) };
                self.sse_commit(&mx)?;
                self.set_xmm(d, v);
            }
            (0x2C | 0x2D, P::None | P::X66) => {
                let (x, y) = if p == P::None {
                    let s = self.read_low(loc, Size::Q)?;
                    (mx.to_int(s as u32, 32, trunc), mx.to_int((s >> 32) as u32, 32, trunc))
                } else {
                    let s = self.read128(loc, true)?;
                    (mx.to_int(s as u64, 32, trunc), mx.to_int((s >> 64) as u64, 32, trunc))
                };
                self.sse_commit(&mx)?;
                self.write_mm(d, x | y << 32);
            }
            (0x2C | 0x2D, _) => {
                let bits = gpr.bits();
                let v = if p == P::F3 {
                    let s = self.read_low(loc, Size::D)? as u32;
                    mx.to_int(s, bits, trunc)
                } else {
                    let s = self.read_low(loc, Size::Q)?;
                    mx.to_int(s, bits, trunc)
                };
                self.sse_commit(&mx)?;
                self.set_reg(d, gpr, v);
            }
            (0x2E | 0x2F, P::None | P::X66) => {
                let signaling = op == 0x2F;
                let o = if p == P::None {
                    let b = self.read_low(loc, Size::D)? as u32;
                    mx.comi(a as u32, b, signaling)
                } else {
                    let b = self.read_low(loc, Size::Q)?;
                    mx.comi(a as u64, b, signaling)
                };
                self.sse_commit(&mx)?;
                let f = match o {
                    Order::Greater => 0,
                    Order::Less => ef::CF,
                    Order::Equal => ef::ZF,
                    Order::Unordered => ef::ZF | ef::PF | ef::CF,
                };
                self.set_arith(f);
            }
            (0x5A, _) => {
                let v = match p {
                    P::None => {
                        let s = self.read_low(loc, Size::Q)?;
                        let x: u64 = mx.convert(s as u32);
                        let y: u64 = mx.convert((s >> 32) as u32);
                        x as u128 | (y as u128) << 64
                    }
                    P::X66 => {
                        let s = self.read128(loc, true)?;
                        let x: u32 = mx.convert(s as u64);
                        let y: u32 = mx.convert((s >> 64) as u64);
                        x as u128 | (y as u128) << 32
                    }
                    P::F3 => {
                        let s = self.read_low(loc, Size::D)? as u32;
                        low64(a, mx.convert::<u32, u64>(s))
                    }
                    P::F2 => {
                        let s = self.read_low(loc, Size::Q)?;
                        low32(a, mx.convert::<u64, u32>(s))
                    }
                };
                self.sse_commit(&mx)?;
                self.set_xmm(d, v);
            }
            (0x5B, P::None | P::X66 | P::F3) => {
                let s = self.read128(loc, true)?;
                let v = if p == P::None {
                    ps(0, s, |_, y| mx.from_int::<u32>(y as i32 as i64))
                } else {
                    ps(0, s, |_, y| mx.to_int(y, 32, p == P::F3) as u32)
                };
                self.sse_commit(&mx)?;
                self.set_xmm(d, v);
            }
            (0xE6, P::F3) => {
                let s = self.read_low(loc, Size::Q)?;
                let x: u64 = mx.from_int(s as u32 as i32 as i64);
                let y: u64 = mx.from_int((s >> 32) as u32 as i32 as i64);
                self.sse_commit(&mx)?;
                self.set_xmm(d, x as u128 | (y as u128) << 64);
            }
            (0xE6, P::X66 | P::F2) => {
                let s = self.read128(loc, true)?;
                let t = p == P::X66;
                let x = mx.to_int(s as u64, 32, t);
                let y = mx.to_int((s >> 64) as u64, 32, t);
                self.sse_commit(&mx)?;
                self.set_xmm(d, x as u128 | (y as u128) << 32);
            }
            _ => return Err(Exit::InvalidOpcode),
        }
        Ok(())
    }

    fn simd_int(&mut self, op: u8, p: P) -> Result<(), Exit> {
        // The forms with F2/F3 prefixes.
        match (op, p) {
            (0x6F | 0x7F | 0x7E, P::F3) | (0x70, P::F2 | P::F3) | (0xD6, _) => return self.simd_int_prefixed(op, p),
            (0x77, P::None) => {
                self.fwait()?;
                self.cpu.ext.fpu.valid = 0;
                return Ok(());
            }
            (_, P::F2 | P::F3) | (0x77, _) | (0x78..=0x7D | 0xD0 | 0xF0, _) => return Err(Exit::InvalidOpcode),
            (0x6C | 0x6D, P::None) => return Err(Exit::InvalidOpcode),
            _ => {}
        }
        let xmm = p == P::X66;
        if !xmm {
            self.fwait()?;
        }
        let loc = self.modrm()?;
        let d = self.modrm_reg();
        let width = if xmm { 128 } else { 64 };
        // Destination value, source value.
        let dst = if xmm { self.xmm(d) } else { self.cpu.ext.fpu.mm(d) as u128 };
        let result: u128 = match op {
            0x6E => {
                let v = self.get(loc, self.gpr_size())?;
                v as u128
            }
            0x7E => {
                let size = self.gpr_size();
                let v = dst as u64 & size.mask();
                self.set(loc, size, v)?;
                if !xmm {
                    self.mmx_mode();
                }
                return Ok(());
            }
            0x6F => {
                if xmm {
                    self.read128(loc, true)?
                } else {
                    self.read_mm(loc)? as u128
                }
            }
            0x7F | 0xE7 => {
                if op == 0xE7 && !matches!(loc, Loc::Mem(_)) {
                    return Err(Exit::InvalidOpcode);
                }
                if xmm {
                    self.write128(loc, dst, true)?;
                } else {
                    match loc {
                        Loc::Mem(at) => self.store(at, Size::Q, dst as u64)?,
                        Loc::Reg(r) => self.cpu.ext.fpu.set_mm(r, dst as u64),
                    }
                    self.mmx_mode();
                }
                return Ok(());
            }
            0x70 => {
                let imm = self.imm8()? as u8;
                if xmm {
                    let s = self.read128(loc, true)?;
                    si::shuffle4(s, imm, 32, 0)
                } else {
                    let s = self.read_mm(loc)? as u128;
                    si::shuffle4(s, imm, 16, 0)
                }
            }
            0x71..=0x73 => {
                let Loc::Reg(r) = loc else { return Err(Exit::InvalidOpcode) };
                let imm = self.imm8()? as u64;
                let src = if xmm { self.xmm(r) } else { self.cpu.ext.fpu.mm(r) as u128 };
                let lane = [16, 32, 64][(op - 0x71) as usize];
                let v = match (op, self.reg_field()) {
                    (_, 2) => si::shift(src, imm, lane, width, 0),
                    (0x71 | 0x72, 4) => si::shift(src, imm, lane, width, 1),
                    (_, 6) => si::shift(src, imm, lane, width, 2),
                    (0x73, 3) if xmm => {
                        if imm > 15 {
                            0
                        } else {
                            src >> (8 * imm)
                        }
                    }
                    (0x73, 7) if xmm => {
                        if imm > 15 {
                            0
                        } else {
                            src << (8 * imm)
                        }
                    }
                    _ => return Err(Exit::InvalidOpcode),
                };
                if xmm {
                    self.set_xmm(r, v);
                } else {
                    self.write_mm(r, v as u64);
                }
                return Ok(());
            }
            0xC4 => {
                let v = match loc {
                    Loc::Reg(r) => self.reg(r, Size::W),
                    Loc::Mem(at) => self.load(at, Size::W)?,
                };
                let imm = self.imm8()? as u32;
                let at = 16 * (imm & if xmm { 7 } else { 3 });
                (dst & !(0xFFFFu128 << at)) | (v as u128) << at
            }
            0xC5 | 0xD7 => {
                let Loc::Reg(r) = loc else { return Err(Exit::InvalidOpcode) };
                let src = if xmm { self.xmm(r) } else { self.cpu.ext.fpu.mm(r) as u128 };
                let v = if op == 0xC5 {
                    let imm = self.imm8()? as u32;
                    (src >> (16 * (imm & if xmm { 7 } else { 3 }))) as u64 & 0xFFFF
                } else {
                    si::byte_mask(src, width) as u64
                };
                self.set_reg(d, self.gpr_size(), v);
                if !xmm {
                    self.mmx_mode();
                }
                return Ok(());
            }
            0xF7 => {
                let Loc::Reg(r) = loc else { return Err(Exit::InvalidOpcode) };
                let mask = if xmm { self.xmm(r) } else { self.cpu.ext.fpu.mm(r) as u128 };
                self.mask_move(dst, mask, width / 8)?;
                if !xmm {
                    self.mmx_mode();
                }
                return Ok(());
            }
            _ => {
                let src = if xmm { self.read128(loc, true)? } else { self.read_mm(loc)? as u128 };
                match si::int_op(op, dst, src, width) {
                    Some(v) => v,
                    None => return Err(Exit::InvalidOpcode),
                }
            }
        };
        if xmm {
            self.set_xmm(d, result);
        } else {
            self.write_mm(d, result as u64);
        }
        Ok(())
    }

    /// `maskmovq`/`maskmovdqu`: the bytes of `v` whose mask byte has its
    /// top bit set, to DS:EDI. In 64-bit mode all `n` bytes at RDI must
    /// be canonical, whatever the mask (none set too): `#GP`, an SS
    /// override ignored (#1335, measured on an Intel Xeon 8370C; AMD's
    /// EPYC 7763 page-faults at RDI first when RDI's page is unmapped).
    /// With no byte set nothing is accessed (no page fault).
    fn mask_move(&mut self, v: u128, mask: u128, n: u32) -> Result<(), Exit> {
        let bits = si::byte_mask(mask, n * 8);
        let di = self.cpu.gpr[reg::EDI] & self.i.addrsize.mask();
        let at = self.linear(Seg::Ds, di, n as usize)?;
        if bits == 0 {
            return Ok(());
        }
        let (first, last) = (bits.trailing_zeros(), 31 - bits.leading_zeros());
        let mut buf = [0u8; 16];
        let span = &mut buf[first as usize..=last as usize];
        let base = at.wrapping_add(first as u64);
        let base = if self.i.long { base } else { base & 0xFFFF_FFFF };
        self.ext_read_for_write(base, span)?;
        let bytes = v.to_le_bytes();
        for i in first..=last {
            if bits & (1 << i) != 0 {
                span[(i - first) as usize] = bytes[i as usize];
            }
        }
        self.ext_write(base, span)?;
        Ok(())
    }

    /// movdqu, movq (F3 7E), pshufhw/pshuflw, movq (66 D6), movq2dq,
    /// movdq2q.
    fn simd_int_prefixed(&mut self, op: u8, p: P) -> Result<(), Exit> {
        let loc = self.modrm()?;
        let d = self.modrm_reg();
        match (op, p) {
            (0x6F, _) => {
                let v = self.read128(loc, false)?;
                self.set_xmm(d, v);
            }
            (0x7F, _) => self.write128(loc, self.xmm(d), false)?,
            (0x7E, _) => {
                let v = self.read_low(loc, Size::Q)?;
                self.set_xmm(d, v as u128);
            }
            (0x70, _) => {
                let imm = self.imm8()? as u8;
                let s = self.read128(loc, true)?;
                let first = if p == P::F3 { 4 } else { 0 };
                self.set_xmm(d, si::shuffle4(s, imm, 16, first));
            }
            (0xD6, P::X66) => match loc {
                Loc::Reg(r) => self.set_xmm(r, self.xmm(d) as u64 as u128),
                Loc::Mem(at) => self.store(at, Size::Q, self.xmm(d) as u64)?,
            },
            (0xD6, P::F3 | P::F2) => {
                let Loc::Reg(r) = loc else { return Err(Exit::InvalidOpcode) };
                self.fwait()?;
                if p == P::F3 {
                    let v = self.cpu.ext.fpu.mm(r);
                    self.mmx_mode();
                    self.set_xmm(d, v as u128);
                } else {
                    let v = self.xmm(r) as u64;
                    self.write_mm(d, v);
                }
            }
            _ => return Err(Exit::InvalidOpcode),
        }
        Ok(())
    }
}
