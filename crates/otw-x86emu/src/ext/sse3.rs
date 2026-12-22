//! SSE3 (#1330): `addsubps`/`addsubpd`, `haddps`/`haddpd`,
//! `hsubps`/`hsubpd`, `movsldup`, `movshdup`, `movddup`, `lddqu`.
//! (`fisttp` is with the x87; `monitor`/`mwait` stay unsupported, as
//! CPUID does not report them.)
//!
//! The packed forms take a 16-byte aligned memory operand; `movddup`
//! reads 8 bytes and `lddqu` 16 anywhere.

use super::sse::{low64, P};
use super::sse_float::Mx;
use crate::decode::{Exec, Loc};
use crate::memory::Memory;
use crate::state::{Exit, Size};

impl<M: Memory> Exec<'_, M> {
    /// `0F 12`/`16` with F3, `0F 12` with F2, `0F 7C`/`7D`/`D0` with 66
    /// or F2, `0F F0` with F2.
    pub(super) fn sse3(&mut self, op: u8, p: P) -> Result<(), Exit> {
        let loc = self.modrm()?;
        let d = self.modrm_reg();
        let a = self.xmm(d);
        let v = match (op, p) {
            // movsldup, movshdup: the even (odd) singles twice.
            (0x12 | 0x16, P::F3) => {
                let s = self.read128(loc, true)?;
                let odd = (op == 0x16) as u32;
                (0..4).fold(0u128, |r, i| r | ((s >> (32 * ((i & !1) | odd))) as u32 as u128) << (32 * i))
            }
            // movddup: the low double twice.
            (0x12, _) => {
                let s = self.read_low(loc, Size::Q)?;
                s as u128 | (s as u128) << 64
            }
            (0xF0, _) => {
                let Loc::Mem(_) = loc else { return Err(Exit::InvalidOpcode) };
                self.read128(loc, false)?
            }
            _ => {
                let b = self.read128(loc, true)?;
                let mut mx = Mx::new(self.cpu.ext.mxcsr);
                let (add, sub) = (0x58, 0x5C);
                let v = if p == P::X66 {
                    let (a0, a1, b0, b1) = (a as u64, (a >> 64) as u64, b as u64, (b >> 64) as u64);
                    let (x, y) = match op {
                        0x7C => (mx.arith(add, a0, a1), mx.arith(add, b0, b1)),
                        0x7D => (mx.arith(sub, a0, a1), mx.arith(sub, b0, b1)),
                        _ => (mx.arith(sub, a0, b0), mx.arith(add, a1, b1)),
                    };
                    low64(0, x) | (y as u128) << 64
                } else {
                    let s = |v: u128, i: u32| (v >> (32 * i)) as u32;
                    let lanes: [u32; 4] = match op {
                        0x7C => [mx.arith(add, s(a, 0), s(a, 1)), mx.arith(add, s(a, 2), s(a, 3)), mx.arith(add, s(b, 0), s(b, 1)), mx.arith(add, s(b, 2), s(b, 3))],
                        0x7D => [mx.arith(sub, s(a, 0), s(a, 1)), mx.arith(sub, s(a, 2), s(a, 3)), mx.arith(sub, s(b, 0), s(b, 1)), mx.arith(sub, s(b, 2), s(b, 3))],
                        _ => [mx.arith(sub, s(a, 0), s(b, 0)), mx.arith(add, s(a, 1), s(b, 1)), mx.arith(sub, s(a, 2), s(b, 2)), mx.arith(add, s(a, 3), s(b, 3))],
                    };
                    lanes.iter().enumerate().fold(0u128, |r, (i, &x)| r | (x as u128) << (32 * i))
                };
                self.sse_commit(&mx)?;
                v
            }
        };
        self.set_xmm(d, v);
        Ok(())
    }
}
