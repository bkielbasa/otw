//! The `0F 3A` map (#1330), each with an imm8: `palignr` (SSSE3, MMX
//! and XMM), SSE4.1's rounds, blends, extracts, inserts, dot products
//! and `mpsadbw`, SSE4.2's string compares (66).
//!
//! A 128-bit memory operand must be 16-byte aligned (`#GP`), but for the
//! string compares, which take any; the scalar, extract and insert forms
//! access only their element.

use super::simd_int as si;
use super::softfloat::Round;
use super::sse::{low32, low64, P};
use super::sse42 as s42;
use super::sse_float::{Lane, Mx};
use crate::decode::{Exec, Loc};
use crate::memory::Memory;
use crate::state::{reg, Exit, Size};

impl<M: Memory> Exec<'_, M> {
    pub(super) fn map3a(&mut self) -> Result<(), Exit> {
        let op = self.byte()?;
        let p = self.prefix();
        match (op, p) {
            (0x0F, P::None) => return self.palignr_mmx(),
            (0x08..=0x0F | 0x14..=0x17 | 0x20..=0x22 | 0x40..=0x42 | 0x60..=0x63, P::X66) => {}
            _ => return Err(Exit::InvalidOpcode),
        }
        let loc = self.modrm()?;
        let imm = self.imm8()? as u8;
        let d = self.modrm_reg();
        let a = self.xmm(d);
        let v = match op {
            0x08..=0x0B => return self.round(op, loc, d, imm),
            0x0C => si::blend(a, self.read128(loc, true)?, 32, |i| imm >> i & 1 != 0),
            0x0D => si::blend(a, self.read128(loc, true)?, 64, |i| imm >> i & 1 != 0),
            0x0E => si::blend(a, self.read128(loc, true)?, 16, |i| imm >> i & 1 != 0),
            0x0F => si::palignr(a, self.read128(loc, true)?, imm, 128),
            0x14..=0x17 => return self.extract(op, loc, a, imm),
            // pinsrb: the low byte of a register or a byte of memory.
            0x20 => {
                let b = match loc {
                    Loc::Reg(r) => self.reg(r, Size::D) & 0xFF,
                    Loc::Mem(at) => self.load(at, Size::B)?,
                };
                let at = 8 * (imm as u32 & 15);
                (a & !(0xFFu128 << at)) | (b as u128) << at
            }
            // insertps: a single from XMM (imm8 bits 7-6) or memory, into
            // lane bits 5-4, then the lanes of bits 3-0 zeroed.
            0x21 => {
                let b = match loc {
                    Loc::Reg(r) => (self.xmm(r) >> (32 * (imm as u32 >> 6))) as u32,
                    Loc::Mem(at) => self.load(at, Size::D)? as u32,
                };
                let at = 32 * ((imm as u32 >> 4) & 3);
                let v = (a & !(0xFFFF_FFFFu128 << at)) | (b as u128) << at;
                si::blend(v, 0, 32, |i| imm >> i & 1 != 0)
            }
            // pinsrd, pinsrq (REX.W).
            0x22 => {
                let (size, lanes) = if self.i.opsize == Size::Q { (Size::Q, 1) } else { (Size::D, 3) };
                let b = self.get(loc, size)? as u128;
                let bits = 8 * size.bytes() as u32;
                let at = bits * (imm as u32 & lanes);
                (a & !((size.mask() as u128) << at)) | b << at
            }
            0x40 | 0x41 => {
                let b = self.read128(loc, true)?;
                let mut mx = Mx::new(self.cpu.ext.mxcsr);
                let v = if op == 0x40 { dot(&mut mx, a, b, imm, |v| v as u32) } else { dot(&mut mx, a, b, imm, |v| v as u64) };
                self.sse_commit(&mx)?;
                v
            }
            0x42 => si::mpsadbw(a, self.read128(loc, true)?, imm),
            _ => return self.string_compare(op, loc, a, imm),
        };
        self.set_xmm(d, v);
        Ok(())
    }

    fn palignr_mmx(&mut self) -> Result<(), Exit> {
        self.fwait()?;
        let loc = self.modrm()?;
        let imm = self.imm8()? as u8;
        let d = self.modrm_reg();
        let a = self.cpu.ext.fpu.mm(d) as u128;
        let b = self.read_mm(loc)? as u128;
        self.write_mm(d, si::palignr(a, b, imm, 64) as u64);
        Ok(())
    }

    /// `roundps`, `roundpd`, `roundss`, `roundsd`: imm8 bits 1-0 the
    /// rounding (bit 2: MXCSR's instead), bit 3 no PE.
    fn round(&mut self, op: u8, loc: Loc, d: u8, imm: u8) -> Result<(), Exit> {
        let mut mx = Mx::new(self.cpu.ext.mxcsr);
        let rc = if imm & 4 != 0 { mx.rc } else { Round::from_bits(imm as u32) };
        let no_pe = imm & 8 != 0;
        let a = self.xmm(d);
        let v = match op {
            0x08 => {
                let b = self.read128(loc, true)?;
                (0..4).fold(0u128, |r, i| r | (mx.integral((b >> (32 * i)) as u32, rc, no_pe) as u128) << (32 * i))
            }
            0x09 => {
                let b = self.read128(loc, true)?;
                (0..2).fold(0u128, |r, i| r | (mx.integral((b >> (64 * i)) as u64, rc, no_pe) as u128) << (64 * i))
            }
            0x0A => {
                let b = self.read_low(loc, Size::D)? as u32;
                low32(a, mx.integral(b, rc, no_pe))
            }
            _ => {
                let b = self.read_low(loc, Size::Q)?;
                low64(a, mx.integral(b, rc, no_pe))
            }
        };
        self.sse_commit(&mx)?;
        self.set_xmm(d, v);
        Ok(())
    }

    /// `pextrb`, `pextrw`, `pextrd`/`pextrq` (REX.W), `extractps`: to
    /// memory the element's size; to a register zero-extended.
    fn extract(&mut self, op: u8, loc: Loc, a: u128, imm: u8) -> Result<(), Exit> {
        let (size, lanes) = match op {
            0x14 => (Size::B, 15),
            0x15 => (Size::W, 7),
            0x16 if self.i.opsize == Size::Q => (Size::Q, 1),
            _ => (Size::D, 3),
        };
        let bits = 8 * size.bytes() as u32;
        let v = (a >> (bits * (imm as u32 & lanes))) as u64 & size.mask();
        match loc {
            Loc::Reg(r) => {
                let to = if size == Size::Q { Size::Q } else { Size::D };
                self.set_reg(r, to, v);
                Ok(())
            }
            Loc::Mem(at) => self.store(at, size, v),
        }
    }

    /// `pcmpestrm` (60), `pcmpestri` (61), `pcmpistrm` (62), `pcmpistri`
    /// (63): the mask to XMM0 or the index to ECX, and the flags.
    fn string_compare(&mut self, op: u8, loc: Loc, a: u128, imm: u8) -> Result<(), Exit> {
        let b = self.read128(loc, false)?;
        let (la, lb) = if op < 0x62 {
            let wide = self.i.opsize == Size::Q;
            let len = |v: u64| s42::explicit_length(if wide { v as i64 } else { v as u32 as i32 as i64 }, imm);
            (len(self.cpu.gpr[reg::EAX]), len(self.cpu.gpr[reg::EDX]))
        } else {
            (s42::implicit_length(a, imm), s42::implicit_length(b, imm))
        };
        let res = s42::compare(a, la, b, lb, imm);
        if op & 1 != 0 {
            self.set_reg(reg::ECX as u8, Size::D, s42::index(res, imm) as u64);
        } else {
            self.set_xmm(0, s42::mask(res, imm));
        }
        self.set_arith(s42::flags(res, la, lb, imm));
        Ok(())
    }
}

/// `dpps` (singles) and `dppd` (doubles): the products of the lanes imm8
/// bits 7-4 pick (else +0), summed in pairs then together, rounded at
/// each step, into the lanes bits 3-0 pick (else +0).
fn dot<T: Lane + Into<u128>>(mx: &mut Mx, a: u128, b: u128, imm: u8, from: fn(u128) -> T) -> u128 {
    let bits = 8 * core::mem::size_of::<T>() as u32;
    let n = 128 / bits;
    let lane = |v: u128, i: u32| from(v >> (bits * i));
    let mut p = [T::ZERO; 4];
    for i in 0..n {
        if imm >> (4 + i) & 1 != 0 {
            p[i as usize] = mx.arith(0x59, lane(a, i), lane(b, i));
        }
    }
    let sum = if n == 4 {
        let x = mx.arith(0x58, p[0], p[1]);
        let y = mx.arith(0x58, p[2], p[3]);
        mx.arith(0x58, x, y)
    } else {
        mx.arith(0x58, p[0], p[1])
    };
    let s: u128 = sum.into();
    (0..n).filter(|&i| imm >> i & 1 != 0).fold(0, |r, i| r | s << (bits * i))
}
