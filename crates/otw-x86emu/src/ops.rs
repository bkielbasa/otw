//! The one-byte opcodes.

use crate::alu;
use crate::decode::{Exec, Loc};
use crate::long::invalid_in_long;
use crate::memory::Memory;
use crate::state::{flags::*, reg, Exit, Seg, Size};

impl<M: Memory> Exec<'_, M> {
    /// Runs the instruction whose first opcode byte is `op` (after the
    /// prefixes).
    pub(crate) fn op(&mut self, op: u8) -> Result<(), Exit> {
        let opsize = self.i.opsize;
        match op {
            _ if self.i.long && invalid_in_long(op) => Err(Exit::InvalidOpcode),
            0x0F => self.op0f(),
            0x00..=0x3F if op & 7 < 6 => self.alu_form(op),
            0x06 | 0x0E | 0x16 | 0x1E => self.push(self.cpu.selector[(op >> 3) as usize] as u64, opsize),
            0x07 | 0x17 | 0x1F => {
                let v = self.pop(opsize)?;
                self.cpu.selector[(op >> 3) as usize] = v as u16;
                Ok(())
            }
            0x27 | 0x2F => {
                let al = self.cpu.gpr[reg::EAX] as u8;
                let (al, f) = alu::decimal_adjust(al, self.cpu.eflags, op == 0x2F);
                self.set_reg(0, Size::B, al as u64);
                self.cpu.eflags = f;
                Ok(())
            }
            0x37 | 0x3F => {
                let ax = self.cpu.gpr[reg::EAX] as u16;
                let (ax, f) = alu::ascii_adjust(ax, self.cpu.eflags, op == 0x3F);
                self.set_reg(0, Size::W, ax as u64);
                self.cpu.eflags = f;
                Ok(())
            }
            0x40..=0x4F => {
                let r = op & 7;
                let (v, f) = alu::inc_dec(self.reg(r, opsize), op >= 0x48, self.cpu.eflags, opsize);
                self.set_reg(r, opsize, v);
                self.set_arith(f);
                Ok(())
            }
            0x50..=0x57 => {
                let size = self.stack_size();
                self.push(self.reg(op & 7 | self.rex_b(), size), size)
            }
            0x58..=0x5F => {
                let size = self.stack_size();
                let v = self.pop(size)?;
                self.set_reg(op & 7 | self.rex_b(), size, v);
                Ok(())
            }
            0x60 => self.pusha(),
            0x61 => self.popa(),
            0x62 => self.bound(),
            0x63 if self.i.long => self.movsxd(),
            0x63 => self.arpl(),
            0x68 => {
                let size = self.stack_size();
                let v = self.imm(size)?;
                self.push(v, size)
            }
            0x6A => {
                let size = self.stack_size();
                let v = self.imm8s(size)?;
                self.push(v, size)
            }
            0x69 | 0x6B => {
                let loc = self.modrm()?;
                let b = if op == 0x69 { self.imm(opsize)? } else { self.imm8s(opsize)? };
                let a = self.get(loc, opsize)?;
                self.imul_into(a, b, opsize);
                Ok(())
            }
            0x6C..=0x6F | 0xE4..=0xE7 | 0xEC..=0xEF | 0xFA | 0xFB => Err(Exit::GeneralProtection),
            0x70..=0x7F => {
                let rel = self.rel(Size::B)?;
                if self.cpu.condition(op & 15) {
                    self.jump(self.next_ip().wrapping_add(rel))?;
                }
                Ok(())
            }
            0x80..=0x83 => {
                let size = if op & 1 == 0 { Size::B } else { opsize };
                let loc = self.modrm()?;
                let imm = if op == 0x81 { self.imm(size)? } else if op == 0x83 { self.imm8s(size)? } else { self.imm8()? };
                self.alu_rm(self.reg_field(), loc, imm, size)
            }
            0x84 | 0x85 => {
                let size = if op & 1 == 0 { Size::B } else { opsize };
                let loc = self.modrm()?;
                let a = self.get(loc, size)?;
                let (_, f) = alu::logic(a & self.reg(self.reg_r(), size), size);
                self.set_arith(f);
                Ok(())
            }
            0x86 | 0x87 => {
                let size = if op & 1 == 0 { Size::B } else { opsize };
                let loc = self.modrm()?;
                let r = self.reg_r();
                let b = self.reg(r, size);
                // With memory, locked always.
                let locked = matches!(loc, Loc::Mem(_)) && !self.i.lock;
                if locked {
                    self.mem.lock_begin();
                }
                let result = self.get_rmw(loc, size).and_then(|a| self.set(loc, size, b).map(|_| a));
                if locked {
                    self.mem.lock_end();
                }
                self.set_reg(r, size, result?);
                Ok(())
            }
            0x88..=0x8B => {
                let size = if op & 1 == 0 { Size::B } else { opsize };
                let loc = self.modrm()?;
                let r = self.reg_r();
                if op < 0x8A {
                    self.set(loc, size, self.reg(r, size))
                } else {
                    let v = self.get(loc, size)?;
                    self.set_reg(r, size, v);
                    Ok(())
                }
            }
            0x8C => {
                let loc = self.modrm()?;
                let s = self.reg_field();
                if s > 5 {
                    return Err(Exit::InvalidOpcode);
                }
                let v = self.cpu.selector[s as usize] as u64;
                match loc {
                    Loc::Reg(_) => self.set(loc, opsize, v),
                    Loc::Mem(_) => self.set(loc, Size::W, v),
                }
            }
            0x8D => {
                let m = self.byte()?;
                self.i.modrm = m;
                if m >= 0xC0 {
                    return Err(Exit::InvalidOpcode);
                }
                let (offset, _) = self.effective(m)?;
                self.set_reg(self.reg_r(), opsize, offset);
                Ok(())
            }
            0x8E => {
                let loc = self.modrm()?;
                let s = self.reg_field();
                if s == Seg::Cs as u8 || s > 5 {
                    return Err(Exit::InvalidOpcode);
                }
                // The selector only; the bases are the embedder's.
                self.cpu.selector[s as usize] = self.get(loc, Size::W)? as u16;
                Ok(())
            }
            0x8F => {
                // The address is computed with ESP after the pop.
                let size = self.stack_size();
                let esp = self.cpu.gpr[reg::ESP];
                self.cpu.gpr[reg::ESP] = self.sp_plus(size.bytes() as u64);
                let loc = self.modrm();
                self.cpu.gpr[reg::ESP] = esp;
                let loc = loc?;
                if self.reg_field() != 0 {
                    return Err(Exit::InvalidOpcode);
                }
                let v = self.pop(size)?;
                self.set(loc, size, v)
            }
            // nop (xchg eax, eax: no zero-extension); with REX.B xchg r8.
            0x90 if self.rex_b() == 0 => Ok(()),
            0x90..=0x97 => {
                let r = op & 7 | self.rex_b();
                let a = self.reg(0, opsize);
                let b = self.reg(r, opsize);
                self.set_reg(0, opsize, b);
                self.set_reg(r, opsize, a);
                Ok(())
            }
            0x98 => {
                // cbw, cwde, cdqe.
                let half = match opsize {
                    Size::W => Size::B,
                    Size::Q => Size::D,
                    _ => Size::W,
                };
                let v = half.sext(self.reg(0, half));
                self.set_reg(0, opsize, v);
                Ok(())
            }
            0x99 => {
                let v = if self.reg(0, opsize) & opsize.sign() != 0 { opsize.mask() } else { 0 };
                self.set_reg(reg::EDX as u8, opsize, v);
                Ok(())
            }
            0x9A | 0xEA | 0xCA | 0xCB | 0xCF => Err(Exit::Unsupported),
            // fwait: no x87 yet, nothing pending (#1321).
            0x9B => Ok(()),
            0x9C => self.push((self.cpu.eflags & !(RF | VM)) as u64, self.stack_size()),
            0x9D => {
                let size = self.stack_size();
                let v = self.pop(size)? as u32;
                let mask = if size == Size::W { USER_POPF & 0xFFFF } else { USER_POPF };
                self.cpu.eflags = (self.cpu.eflags & !mask) | (v & mask) | RESERVED1;
                Ok(())
            }
            0x9E => {
                let ah = (self.cpu.gpr[reg::EAX] >> 8) as u32 & 0xFF;
                self.set_flags(SF | ZF | AF | PF | CF, ah);
                Ok(())
            }
            0x9F => {
                // AH, even with a REX prefix.
                let g = &mut self.cpu.gpr[reg::EAX];
                *g = (*g & !0xFF00) | ((self.cpu.eflags & 0xFF) as u64) << 8;
                Ok(())
            }
            0xA0..=0xA3 => {
                let size = if op & 1 == 0 { Size::B } else { opsize };
                // A 64-bit offset in 64-bit mode (movabs), 32 with 67.
                let offset = match self.i.addrsize {
                    Size::W => self.imm16()?,
                    Size::Q => self.imm64()?,
                    _ => self.imm32()?,
                };
                let at = self.linear(Seg::Ds, offset)?;
                if op < 0xA2 {
                    let v = self.load(at, size)?;
                    self.set_reg(0, size, v);
                    Ok(())
                } else {
                    self.store(at, size, self.reg(0, size))
                }
            }
            0xA4..=0xA7 | 0xAA..=0xAF => self.string(op),
            0xA8 | 0xA9 => {
                let size = if op & 1 == 0 { Size::B } else { opsize };
                let imm = self.imm(size)?;
                let (_, f) = alu::logic(self.reg(0, size) & imm, size);
                self.set_arith(f);
                Ok(())
            }
            0xB0..=0xB7 => {
                let v = self.imm8()?;
                self.set_reg(op & 7 | self.rex_b(), Size::B, v);
                Ok(())
            }
            0xB8..=0xBF => {
                // With REX.W a 64-bit immediate (movabs).
                let v = if opsize == Size::Q { self.imm64()? } else { self.imm(opsize)? };
                self.set_reg(op & 7 | self.rex_b(), opsize, v);
                Ok(())
            }
            0xC0 | 0xC1 | 0xD0..=0xD3 => self.group2(op),
            0xC2 | 0xC3 => {
                let extra = if op == 0xC2 { self.imm16()? } else { 0 };
                let target = self.pop(self.stack_size())?;
                self.cpu.gpr[reg::ESP] = self.sp_plus(extra);
                self.jump(target)
            }
            // les/lds; with a register, VEX (no AVX: #UD).
            0xC4 | 0xC5 => match self.modrm()? {
                Loc::Reg(_) => Err(Exit::InvalidOpcode),
                Loc::Mem(_) => Err(Exit::Unsupported),
            },
            0xC6 | 0xC7 => {
                let size = if op & 1 == 0 { Size::B } else { opsize };
                let loc = self.modrm()?;
                if self.reg_field() != 0 {
                    return Err(Exit::InvalidOpcode);
                }
                let v = self.imm(size)?;
                self.set(loc, size, v)
            }
            0xC8 => self.enter(),
            0xC9 => {
                let size = self.stack_size();
                self.cpu.gpr[reg::ESP] = self.cpu.gpr[reg::EBP];
                let v = self.pop(size)?;
                self.set_reg(reg::EBP as u8, size, v);
                Ok(())
            }
            0xCC => {
                self.cpu.rip = self.next_ip();
                Err(Exit::Breakpoint)
            }
            0xCD => {
                let n = self.byte()?;
                self.cpu.rip = self.next_ip();
                Err(Exit::Interrupt(n))
            }
            0xCE => {
                if self.cpu.eflags & OF != 0 {
                    self.cpu.rip = self.next_ip();
                    return Err(Exit::Interrupt(4));
                }
                Ok(())
            }
            0xD4 => {
                let base = self.imm8()?;
                if base == 0 {
                    return Err(Exit::DivideError);
                }
                let al = self.reg(0, Size::B);
                let ax = (al / base) << 8 | (al % base);
                self.set_reg(0, Size::W, ax);
                self.set_arith(alu::szp(ax & 0xFF, Size::B));
                Ok(())
            }
            0xD5 => {
                let base = self.imm8()?;
                let ax = self.reg(0, Size::W);
                let al = ((ax & 0xFF) + (ax >> 8) * base) & 0xFF;
                self.set_reg(0, Size::W, al);
                self.set_arith(alu::szp(al, Size::B));
                Ok(())
            }
            // salc (undocumented): AL = CF ? FF : 0.
            0xD6 => {
                let v = if self.cpu.eflags & CF != 0 { 0xFF } else { 0 };
                self.set_reg(0, Size::B, v);
                Ok(())
            }
            0xD7 => {
                let amask = self.i.addrsize.mask();
                let offset = self.cpu.gpr[reg::EBX].wrapping_add(self.reg(0, Size::B)) & amask;
                let at = self.linear(Seg::Ds, offset)?;
                let v = self.load(at, Size::B)?;
                self.set_reg(0, Size::B, v);
                Ok(())
            }
            0xD8..=0xDF => self.x87(op),
            0xE0..=0xE3 => {
                let rel = self.rel(Size::B)?;
                let asize = self.i.addrsize;
                let mut count = self.reg(reg::ECX as u8, asize);
                let taken = if op == 0xE3 {
                    count == 0
                } else {
                    count = count.wrapping_sub(1) & asize.mask();
                    self.set_reg(reg::ECX as u8, asize, count);
                    let zf = self.cpu.eflags & ZF != 0;
                    count != 0 && (op == 0xE2 || (op == 0xE1) == zf)
                };
                if taken {
                    self.jump(self.next_ip().wrapping_add(rel))?;
                }
                Ok(())
            }
            0xE8 => {
                let rel = self.rel(self.rel_size())?;
                let next = self.next_ip();
                // The target is checked before anything is pushed.
                self.jump(next.wrapping_add(rel))?;
                self.push(next, self.branch_size())
            }
            0xE9 | 0xEB => {
                let rel = self.rel(if op == 0xEB { Size::B } else { self.rel_size() })?;
                self.jump(self.next_ip().wrapping_add(rel))
            }
            0xF1 => {
                self.cpu.rip = self.next_ip();
                Err(Exit::Interrupt(1))
            }
            0xF4 => Err(Exit::Halt),
            0xF5 => {
                self.cpu.eflags ^= CF;
                Ok(())
            }
            0xF6 | 0xF7 => self.group3(op),
            0xF8 | 0xF9 => {
                self.set_flags(CF, if op == 0xF9 { CF } else { 0 });
                Ok(())
            }
            0xFC | 0xFD => {
                self.set_flags(DF, if op == 0xFD { DF } else { 0 });
                Ok(())
            }
            0xFE => {
                let loc = self.modrm()?;
                match self.reg_field() {
                    r @ 0..=1 => self.inc_dec_rm(loc, r == 1, Size::B),
                    _ => Err(Exit::InvalidOpcode),
                }
            }
            0xFF => self.group5(),
            // 26 2E 36 3E 64 65 66 67 F0 F2 F3 are prefixes; 82 is 80.
            _ => Err(Exit::InvalidOpcode),
        }
    }

    /// Opcodes 00-3D: the eight operations in their six forms.
    fn alu_form(&mut self, op: u8) -> Result<(), Exit> {
        let kind = op >> 3;
        let size = if op & 1 == 0 { Size::B } else { self.i.opsize };
        match op & 7 {
            0 | 1 => {
                let loc = self.modrm()?;
                let src = self.reg(self.reg_r(), size);
                self.alu_rm(kind, loc, src, size)
            }
            2 | 3 => {
                let loc = self.modrm()?;
                let b = self.get(loc, size)?;
                let r = self.reg_r();
                self.alu_reg(kind, r, b, size);
                Ok(())
            }
            _ => {
                let b = self.imm(size)?;
                self.alu_reg(kind, 0, b, size);
                Ok(())
            }
        }
    }

    #[inline(always)]
    fn alu_reg(&mut self, kind: u8, r: u8, b: u64, size: Size) {
        let (v, f) = alu::arith(kind, self.reg(r, size), b, self.cf(), size);
        if kind != 7 {
            self.set_reg(r, size, v);
        }
        self.set_arith(f);
    }

    /// `op` of the r/m destination `loc` with `src`.
    #[inline(always)]
    pub(crate) fn alu_rm(&mut self, kind: u8, loc: Loc, src: u64, size: Size) -> Result<(), Exit> {
        if kind == 7 {
            let a = self.get(loc, size)?;
            let (_, f) = alu::sub(a, src, 0, size);
            self.set_arith(f);
            return Ok(());
        }
        let a = self.get_rmw(loc, size)?;
        let (v, f) = alu::arith(kind, a, src, self.cf(), size);
        self.set(loc, size, v)?;
        self.set_arith(f);
        Ok(())
    }

    fn inc_dec_rm(&mut self, loc: Loc, down: bool, size: Size) -> Result<(), Exit> {
        let a = self.get_rmw(loc, size)?;
        let (v, f) = alu::inc_dec(a, down, self.cpu.eflags, size);
        self.set(loc, size, v)?;
        self.set_arith(f);
        Ok(())
    }

    /// The signed product `a * b` into the ModRM `reg` (imul with two or
    /// three operands). CF = OF = whether it was cut; SF, ZF, PF
    /// (undefined) from the result, AF cleared.
    pub(crate) fn imul_into(&mut self, a: u64, b: u64, size: Size) {
        let full = (size.sext(a) as i64 as i128) * (size.sext(b) as i64 as i128);
        let r = full as u64 & size.mask();
        let mut f = alu::szp(r, size);
        if size.sext(r) as i64 as i128 != full {
            f |= CF | OF;
        }
        self.set_reg(self.reg_r(), size, r);
        self.set_arith(f);
    }

    /// C0 C1 D0-D3: shifts and rotates by an immediate, 1 or CL.
    fn group2(&mut self, op: u8) -> Result<(), Exit> {
        let size = if op & 1 == 0 { Size::B } else { self.i.opsize };
        let loc = self.modrm()?;
        let count = match op {
            0xC0 | 0xC1 => self.imm8()?,
            0xD0 | 0xD1 => 1,
            _ => self.reg(reg::ECX as u8, Size::B),
        } as u32;
        let count = count & if size == Size::Q { 63 } else { 31 };
        let a = self.get_rmw(loc, size)?;
        if count == 0 {
            // No flags, the value as it was, but written back (as QEMU
            // does: a read-only page faults).
            return self.set(loc, size, a);
        }
        let (v, f) = alu::shift(self.reg_field(), a, count, self.cpu.eflags, size);
        self.set(loc, size, v)?;
        self.cpu.eflags = f;
        Ok(())
    }

    /// F6 F7: test, not, neg, mul, imul, div, idiv.
    fn group3(&mut self, op: u8) -> Result<(), Exit> {
        let size = if op & 1 == 0 { Size::B } else { self.i.opsize };
        let loc = self.modrm()?;
        match self.reg_field() {
            0 | 1 => {
                let imm = self.imm(size)?;
                let a = self.get(loc, size)?;
                let (_, f) = alu::logic(a & imm, size);
                self.set_arith(f);
                Ok(())
            }
            2 => {
                let a = self.get_rmw(loc, size)?;
                self.set(loc, size, !a & size.mask())
            }
            3 => {
                let a = self.get_rmw(loc, size)?;
                let (v, f) = alu::sub(0, a, 0, size);
                self.set(loc, size, v)?;
                self.set_arith(f);
                Ok(())
            }
            4 | 5 => {
                let b = self.get(loc, size)?;
                self.multiply(b, size, self.reg_field() == 5);
                Ok(())
            }
            r => {
                let b = self.get(loc, size)?;
                self.divide(b, size, r == 7)
            }
        }
    }

    /// The accumulator's halves of `size`: (low, high) registers, AL/AH
    /// for bytes.
    fn acc_parts(&self, size: Size) -> (u64, u64) {
        match size {
            // AL, AH (even with a REX prefix).
            Size::B => (self.reg(0, Size::B), (self.cpu.gpr[reg::EAX] >> 8) & 0xFF),
            _ => (self.reg(0, size), self.reg(reg::EDX as u8, size)),
        }
    }

    fn set_acc_parts(&mut self, size: Size, low: u64, high: u64) {
        match size {
            Size::B => self.set_reg(0, Size::W, (high & 0xFF) << 8 | (low & 0xFF)),
            _ => {
                self.set_reg(0, size, low);
                self.set_reg(reg::EDX as u8, size, high);
            }
        }
    }

    /// `mul`/`imul` of the accumulator by `b`. CF = OF = whether the high
    /// half matters; SF, ZF, PF (undefined) from the low half; AF cleared.
    fn multiply(&mut self, b: u64, size: Size, signed: bool) {
        let (a, _) = self.acc_parts(size);
        let bits = size.bits();
        let full: u128 = if signed {
            ((size.sext(a) as i64 as i128) * (size.sext(b) as i64 as i128)) as u128
        } else {
            a as u128 * b as u128
        };
        let low = full as u64 & size.mask();
        let high = (full >> bits) as u64 & size.mask();
        let wide = if signed { size.sext(low) as i64 as i128 != full as i128 } else { high != 0 };
        self.set_acc_parts(size, low, high);
        let mut f = alu::szp(low, size);
        if wide {
            f |= CF | OF;
        }
        self.set_arith(f);
    }

    /// `div`/`idiv` of the double accumulator by `b`: `#DE` for zero or a
    /// quotient too big. The flags (all undefined) are left as they were.
    fn divide(&mut self, b: u64, size: Size, signed: bool) -> Result<(), Exit> {
        if b == 0 {
            return Err(Exit::DivideError);
        }
        let bits = size.bits();
        let (low, high) = match size {
            Size::B => {
                let ax = self.reg(0, Size::W);
                (ax & 0xFF, ax >> 8)
            }
            _ => self.acc_parts(size),
        };
        let dividend = (high as u128) << bits | low as u128;
        let (q, r) = if signed {
            let wide = 2 * bits;
            let n = ((dividend << (128 - wide)) as i128) >> (128 - wide);
            let d = size.sext(b) as i64 as i128;
            // (i128::MIN / -1, from a 128-bit dividend, overflows.)
            let q = n.checked_div(d).ok_or(Exit::DivideError)?;
            let min = -(1i128 << (bits - 1));
            let max = (1i128 << (bits - 1)) - 1;
            if q < min || q > max {
                return Err(Exit::DivideError);
            }
            (q as u64 & size.mask(), n.wrapping_rem(d) as u64 & size.mask())
        } else {
            let q = dividend / b as u128;
            if q > size.mask() as u128 {
                return Err(Exit::DivideError);
            }
            (q as u64, (dividend % b as u128) as u64)
        };
        self.set_acc_parts(size, q, r);
        Ok(())
    }

    /// FF: inc, dec, call, call far, jmp, jmp far, push.
    fn group5(&mut self) -> Result<(), Exit> {
        let opsize = self.i.opsize;
        let loc = self.modrm()?;
        match self.reg_field() {
            r @ 0..=1 => self.inc_dec_rm(loc, r == 1, opsize),
            2 => {
                let size = self.branch_size();
                let target = self.get(loc, size)?;
                self.jump(target)?;
                self.push(self.next_ip(), size)
            }
            4 => {
                let target = self.get(loc, self.branch_size())?;
                self.jump(target)
            }
            6 => {
                let size = self.stack_size();
                let v = self.get(loc, size)?;
                self.push(v, size)
            }
            3 | 5 => match loc {
                Loc::Reg(_) => Err(Exit::InvalidOpcode),
                Loc::Mem(_) => Err(Exit::Unsupported),
            },
            _ => Err(Exit::InvalidOpcode),
        }
    }

    /// The general registers as `pusha` stores them, from EDI up.
    fn pusha(&mut self) -> Result<(), Exit> {
        let size = self.i.opsize;
        let n = size.bytes();
        let mut buf = [0u8; 32];
        for (slot, r) in (0..8).rev().enumerate() {
            let v = self.reg(r as u8, size);
            buf[slot * n..slot * n + n].copy_from_slice(&v.to_le_bytes()[..n]);
        }
        let total = 8 * n as u64;
        self.stack_write(total.wrapping_neg(), &buf[..8 * n])?;
        self.cpu.gpr[reg::ESP] = self.cpu.gpr[reg::ESP].wrapping_sub(total) & 0xFFFF_FFFF;
        Ok(())
    }

    fn popa(&mut self) -> Result<(), Exit> {
        let size = self.i.opsize;
        let n = size.bytes();
        let mut buf = [0u8; 32];
        self.stack_read(0, &mut buf[..8 * n])?;
        for (slot, r) in (0..8u8).rev().enumerate() {
            if r as usize == reg::ESP {
                continue;
            }
            let mut b = [0u8; 8];
            b[..n].copy_from_slice(&buf[slot * n..slot * n + n]);
            self.set_reg(r, size, u64::from_le_bytes(b));
        }
        self.cpu.gpr[reg::ESP] = self.cpu.gpr[reg::ESP].wrapping_add(8 * n as u64) & 0xFFFF_FFFF;
        Ok(())
    }

    /// 62: `bound` (with a register: EVEX, no AVX-512: `#UD`).
    fn bound(&mut self) -> Result<(), Exit> {
        let size = self.i.opsize;
        let at = self.modrm_mem()?;
        let index = size.sext(self.reg(self.reg_field(), size)) as i64;
        let lower = size.sext(self.load(at, size)?) as i64;
        let upper = size.sext(self.load((at + size.bytes() as u64) & 0xFFFF_FFFF, size)?) as i64;
        if index < lower || index > upper {
            return Err(Exit::BoundRange);
        }
        Ok(())
    }

    /// 63: `arpl` r/m16, r16.
    fn arpl(&mut self) -> Result<(), Exit> {
        let loc = self.modrm()?;
        let src = self.reg(self.reg_field(), Size::W);
        let dest = self.get_rmw(loc, Size::W)?;
        // Written back either way (a read-only page faults).
        let raise = dest & 3 < src & 3;
        self.set(loc, Size::W, if raise { (dest & !3) | (src & 3) } else { dest })?;
        self.set_flags(ZF, if raise { ZF } else { 0 });
        Ok(())
    }

    /// C8: `enter` size, level.
    fn enter(&mut self) -> Result<(), Exit> {
        let size = self.stack_size();
        let n = size.bytes() as u64;
        let alloc = self.imm16()?;
        let level = self.imm8()? & 31;
        self.push(self.reg(reg::EBP as u8, size), size)?;
        let frame = self.cpu.gpr[reg::ESP];
        if level > 0 {
            let mut bp = self.cpu.gpr[reg::EBP];
            for _ in 1..level {
                bp = bp.wrapping_sub(n) & self.sp_mask();
                let at = self.linear_in(Seg::Ss, bp)?;
                let v = self.load(at, size)?;
                self.push(v, size)?;
            }
            self.push(frame, size)?;
        }
        // With a 32- or 64-bit stack all of EBP/RBP, whatever the operand
        // size.
        self.cpu.gpr[reg::EBP] = frame;
        self.cpu.gpr[reg::ESP] = self.sp_plus(alloc.wrapping_neg());
        Ok(())
    }
}
