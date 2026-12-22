//! The `0F 38` map (#1330): SSSE3 on MMX (no prefix) and XMM (66),
//! SSE4.1 and `pcmpgtq` (66), `crc32` (F2).
//!
//! A 128-bit memory operand must be 16-byte aligned (`#GP`), but for
//! `pmovsx*`/`pmovzx*`, which read only the bytes they widen; MMX forms
//! read 8 bytes anywhere. Another prefix, or an opcode not here, is
//! `#UD` (`movbe`, AVX and later are not reported).

use super::simd_int as si;
use super::sse::P;
use crate::decode::{Exec, Loc};
use crate::memory::Memory;
use crate::state::{flags as ef, Exit, Size};

impl<M: Memory> Exec<'_, M> {
    pub(super) fn map38(&mut self) -> Result<(), Exit> {
        let op = self.byte()?;
        let p = self.prefix();
        match (op, p) {
            (0xF0 | 0xF1, P::F2) => return self.crc32(op),
            (0x00..=0x0B | 0x1C..=0x1E, P::None) => return self.ssse3_mmx(op),
            (0x00..=0x0B | 0x10 | 0x14 | 0x15 | 0x17 | 0x1C..=0x1E | 0x20..=0x25 | 0x28..=0x2B | 0x30..=0x35 | 0x37..=0x41, P::X66) => {}
            _ => return Err(Exit::InvalidOpcode),
        }
        let loc = self.modrm()?;
        let d = self.modrm_reg();
        let a = self.xmm(d);
        let v = match op {
            0x20..=0x25 | 0x30..=0x35 => {
                let (from, to) = [(8, 16), (8, 32), (8, 64), (16, 32), (16, 64), (32, 64)][(op & 7) as usize];
                let src = match loc {
                    Loc::Reg(r) => self.xmm(r),
                    Loc::Mem(at) => {
                        let size = match 128 / to * from {
                            16 => Size::W,
                            32 => Size::D,
                            _ => Size::Q,
                        };
                        self.load(at, size)? as u128
                    }
                };
                si::widen(src, from, to, op < 0x30)
            }
            // movntdqa.
            0x2A => {
                let Loc::Mem(_) = loc else { return Err(Exit::InvalidOpcode) };
                self.read128(loc, true)?
            }
            // pblendvb, blendvps, blendvpd: by the top bits of XMM0's lanes.
            0x10 | 0x14 | 0x15 => {
                let b = self.read128(loc, true)?;
                let lane = match op {
                    0x10 => 8,
                    0x14 => 32,
                    _ => 64,
                };
                let m = self.xmm(0);
                si::blend(a, b, lane, |i| (m >> (lane * i + lane - 1)) & 1 != 0)
            }
            // ptest: ZF when a & b is zero, CF when !a & b is.
            0x17 => {
                let b = self.read128(loc, true)?;
                let zf = if a & b == 0 { ef::ZF } else { 0 };
                let cf = if !a & b == 0 { ef::CF } else { 0 };
                self.set_arith(zf | cf);
                return Ok(());
            }
            0x41 => si::phminposuw(self.read128(loc, true)?),
            _ => {
                let b = self.read128(loc, true)?;
                si::int_op38(op, a, b, 128).ok_or(Exit::InvalidOpcode)?
            }
        };
        self.set_xmm(d, v);
        Ok(())
    }

    /// An SSSE3 instruction on MMX registers: `#MF` first if an x87
    /// exception is pending, then MMX mode.
    fn ssse3_mmx(&mut self, op: u8) -> Result<(), Exit> {
        self.fwait()?;
        let loc = self.modrm()?;
        let d = self.modrm_reg();
        let a = self.cpu.ext.fpu.mm(d) as u128;
        let b = self.read_mm(loc)? as u128;
        let v = si::int_op38(op, a, b, 64).ok_or(Exit::InvalidOpcode)?;
        self.write_mm(d, v as u64);
        Ok(())
    }

    /// `crc32 r32/r64, r/m8` (`F0`) and `r/m16/32/64` (`F1`; 66 for 16
    /// bits, REX.W 64): CRC-32C, the flags left as they were.
    fn crc32(&mut self, op: u8) -> Result<(), Exit> {
        let loc = self.modrm()?;
        let size = if op == 0xF0 { Size::B } else { self.i.opsize };
        let v = self.get(loc, size)?;
        let r = self.reg_r();
        let dest = if self.i.opsize == Size::Q { Size::Q } else { Size::D };
        let crc = super::sse42::crc32c(self.reg(r, Size::D) as u32, v, size.bytes());
        self.set_reg(r, dest, crc as u64);
        Ok(())
    }
}
