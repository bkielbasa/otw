//! The string instructions: movs, cmps, stos, lods, scas, with `rep`.
//!
//! Each iteration does its accesses first and then moves ESI/EDI/ECX
//! (and sets the flags), so a fault leaves the iterations before it done
//! and EIP at the instruction: running it again goes on from there.

use crate::alu;
use crate::decode::{Exec, REP_CHUNK};
use crate::memory::Memory;
use crate::state::{flags::*, reg, Exit, Seg, Size};

impl<M: Memory> Exec<'_, M> {
    /// A4-A7, AA-AF.
    pub(crate) fn string(&mut self, op: u8) -> Result<(), Exit> {
        let size = if op & 1 == 0 { Size::B } else { self.i.opsize };
        let kind = op & 0xFE;
        if self.i.rep == 0 {
            return self.string_once(kind, size);
        }
        self.i.committed = true;
        let asize = self.i.addrsize;
        let compares = kind == 0xA6 || kind == 0xAE;
        for _ in 0..REP_CHUNK {
            let count = self.reg(reg::ECX as u8, asize);
            if count == 0 {
                return Ok(());
            }
            self.string_once(kind, size)?;
            self.set_reg(reg::ECX as u8, asize, count - 1);
            if compares {
                let zf = self.cpu.eflags & ZF != 0;
                // repe stops when unequal, repne when equal.
                if zf != (self.i.rep == 0xF3) {
                    return Ok(());
                }
            }
        }
        if self.reg(reg::ECX as u8, asize) != 0 {
            // Not done: this instruction again, next step.
            self.i.branch = Some(self.i.start);
        }
        Ok(())
    }

    /// The linear address of ESI (in DS or the override) or EDI (in ES)
    /// for one element of `size` (64-bit mode: all its bytes canonical).
    #[inline(always)]
    fn string_at(&self, r: usize, size: Size) -> Result<u64, Exit> {
        let offset = self.cpu.gpr[r] & self.i.addrsize.mask();
        let seg = if r == reg::EDI { Seg::Es } else { self.seg_or(Seg::Ds) };
        self.linear_in(seg, offset, size.bytes())
    }

    /// Moves ESI or EDI by the operand size, back when DF is set.
    #[inline(always)]
    fn string_advance(&mut self, r: usize, size: Size) {
        let asize = self.i.addrsize;
        let n = size.bytes() as u64;
        let delta = if self.cpu.eflags & DF != 0 { n.wrapping_neg() } else { n };
        let v = self.reg(r as u8, asize).wrapping_add(delta);
        self.set_reg(r as u8, asize, v);
    }

    fn string_once(&mut self, kind: u8, size: Size) -> Result<(), Exit> {
        match kind {
            0xA4 => {
                let v = self.load(self.string_at(reg::ESI, size)?, size)?;
                self.store(self.string_at(reg::EDI, size)?, size, v)?;
                self.string_advance(reg::ESI, size);
                self.string_advance(reg::EDI, size);
            }
            0xA6 => {
                let a = self.load(self.string_at(reg::ESI, size)?, size)?;
                let b = self.load(self.string_at(reg::EDI, size)?, size)?;
                let (_, f) = alu::sub(a, b, 0, size);
                self.set_arith(f);
                self.string_advance(reg::ESI, size);
                self.string_advance(reg::EDI, size);
            }
            0xAA => {
                self.store(self.string_at(reg::EDI, size)?, size, self.reg(0, size))?;
                self.string_advance(reg::EDI, size);
            }
            0xAC => {
                let v = self.load(self.string_at(reg::ESI, size)?, size)?;
                self.set_reg(0, size, v);
                self.string_advance(reg::ESI, size);
            }
            _ => {
                let b = self.load(self.string_at(reg::EDI, size)?, size)?;
                let (_, f) = alu::sub(self.reg(0, size), b, 0, size);
                self.set_arith(f);
                self.string_advance(reg::EDI, size);
            }
        }
        Ok(())
    }
}
