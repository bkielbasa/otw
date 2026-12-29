//! The two-byte opcodes (`0F xx`).

use crate::alu;
use crate::decode::{Exec, Loc};
use crate::memory::Memory;
use crate::state::{flags::*, reg, Exit, Mode, Seg, Size};

impl<M: Memory> Exec<'_, M> {
    pub(crate) fn op0f(&mut self) -> Result<(), Exit> {
        let op = self.byte()?;
        self.i.op = op;
        self.i.map0f = true;
        let opsize = self.i.opsize;
        match op {
            // swapgs: privileged.
            0x01 if self.i.long && self.peek(0)? == 0xF8 => Err(Exit::GeneralProtection),
            // lldt, ltr; lgdt, lidt, invlpg, lmsw: privileged (#2348).
            0x00 if matches!(self.peek(0)? >> 3 & 7, 2 | 3) => Err(Exit::GeneralProtection),
            0x01 if matches!((self.peek(0)?, self.peek(0)? >> 3 & 7), (0..=0xBF, 2 | 3 | 7) | (_, 6)) => Err(Exit::GeneralProtection),
            // sldt, str, ..., sgdt, sidt, smsw, xgetbv, rdtscp, ...
            0x00 | 0x01 | 0x02 | 0x03 => Err(Exit::Unsupported),
            0x05 if self.i.long => self.syscall(),
            // sysret: privileged in 64-bit mode.
            0x07 if self.i.long => Err(Exit::GeneralProtection),
            // syscall and sysret are #UD in 32-bit mode (Intel).
            0x05 | 0x07 => Err(Exit::InvalidOpcode),
            // clts, invd, wbinvd, mov to/from CR/DR, wrmsr, rdmsr, rdpmc,
            // sysexit: privileged.
            0x06 | 0x08 | 0x09 | 0x20..=0x23 | 0x30 | 0x32 | 0x33 | 0x35 => Err(Exit::GeneralProtection),
            // ud2, ud1, ud0.
            0x0B | 0xB9 | 0xFF => Err(Exit::InvalidOpcode),
            // prefetch/prefetchw: no access, no fault.
            0x0D => {
                self.modrm_mem()?;
                Ok(())
            }
            // Hint NOPs (prefetchNTA..., nop r/m, endbr32): no access.
            0x18..=0x1F => {
                let m = self.byte()?;
                self.i.modrm = m;
                if m < 0xC0 {
                    self.effective(m)?;
                }
                Ok(())
            }
            0x31 => {
                let tsc = (self.cpu.config.rdtsc)(self.cpu.retired);
                self.cpu.gpr[reg::EAX] = tsc & 0xFFFF_FFFF;
                self.cpu.gpr[reg::EDX] = tsc >> 32;
                Ok(())
            }
            0x34 => {
                self.cpu.rip = self.next_ip();
                Err(Exit::Sysenter)
            }
            0x40..=0x4F => {
                let loc = self.modrm()?;
                // The source is read whether or not it moves.
                let v = self.get(loc, opsize)?;
                if self.cpu.condition(op & 15) {
                    self.set_reg(self.reg_r(), opsize, v);
                } else if self.i.long && opsize == Size::D {
                    // A 32-bit destination is written (zero-extended)
                    // even when nothing moves.
                    let r = self.reg_r();
                    self.set_reg(r, Size::D, self.reg(r, Size::D));
                }
                Ok(())
            }
            0x80..=0x8F => {
                let rel = self.rel(self.rel_size())?;
                if self.cpu.condition(op & 15) {
                    self.jump(self.next_ip().wrapping_add(rel))?;
                }
                Ok(())
            }
            0x90..=0x9F => {
                let loc = self.modrm()?;
                let v = self.cpu.condition(op & 15) as u64;
                self.set(loc, Size::B, v)
            }
            0xA0 | 0xA8 => {
                let seg = if op == 0xA0 { Seg::Fs } else { Seg::Gs };
                self.push(self.cpu.selector[seg as usize] as u64, self.stack_size())
            }
            0xA1 | 0xA9 => {
                let seg = if op == 0xA1 { Seg::Fs } else { Seg::Gs };
                let v = self.pop(self.stack_size())?;
                self.cpu.selector[seg as usize] = v as u16;
                Ok(())
            }
            0xA2 => {
                let leaf = self.cpu.gpr[reg::EAX] as u32;
                let sub = self.cpu.gpr[reg::ECX] as u32;
                let cpuid = if self.cpu.mode == Mode::Long64 { self.cpu.config.cpuid64 } else { self.cpu.config.cpuid };
                let [a, b, c, d] = cpuid(leaf, sub);
                self.cpu.gpr[reg::EAX] = a as u64;
                self.cpu.gpr[reg::EBX] = b as u64;
                self.cpu.gpr[reg::ECX] = c as u64;
                self.cpu.gpr[reg::EDX] = d as u64;
                Ok(())
            }
            0xA3 | 0xAB | 0xB3 | 0xBB => {
                let loc = self.modrm()?;
                let offset = self.reg(self.reg_r(), opsize);
                self.bit_op(op, loc, offset, true)
            }
            0xBA => {
                let loc = self.modrm()?;
                let offset = self.imm8()?;
                let kind = match self.reg_field() {
                    4 => 0xA3,
                    5 => 0xAB,
                    6 => 0xB3,
                    7 => 0xBB,
                    _ => return Err(Exit::InvalidOpcode),
                };
                self.bit_op(kind, loc, offset, false)
            }
            0xA4 | 0xA5 | 0xAC | 0xAD => {
                let loc = self.modrm()?;
                let count = if op & 1 == 0 { self.imm8()? } else { self.reg(reg::ECX as u8, Size::B) } as u32;
                let n = count & if opsize == Size::Q { 63 } else { 31 };
                let src = self.reg(self.reg_r(), opsize);
                let dest = self.get_rmw(loc, opsize)?;
                if n == 0 {
                    // Written back as it was (as QEMU does).
                    return self.set(loc, opsize, dest);
                }
                let (v, f) = alu::double_shift(op >= 0xAC, dest, src, n, self.cpu.eflags, opsize);
                self.set(loc, opsize, v)?;
                self.cpu.eflags = f;
                Ok(())
            }
            0xAE => self.group15(),
            0xAF => {
                let loc = self.modrm()?;
                let b = self.get(loc, opsize)?;
                let a = self.reg(self.reg_r(), opsize);
                self.imul_into(a, b, opsize);
                Ok(())
            }
            0xB0 | 0xB1 => {
                let size = if op & 1 == 0 { Size::B } else { opsize };
                let loc = self.modrm()?;
                let src = self.reg(self.reg_r(), size);
                let dest = self.get_rmw(loc, size)?;
                let acc = self.reg(0, size);
                let (_, f) = alu::sub(acc, dest, 0, size);
                if acc == dest {
                    self.set(loc, size, src)?;
                } else {
                    // The destination is written back as it was.
                    self.set(loc, size, dest)?;
                    self.set_reg(0, size, dest);
                }
                self.set_arith(f);
                Ok(())
            }
            // lss, lfs, lgs (far pointers).
            0xB2 | 0xB4 | 0xB5 => match self.modrm()? {
                Loc::Reg(_) => Err(Exit::InvalidOpcode),
                Loc::Mem(_) => Err(Exit::Unsupported),
            },
            0xB6 | 0xB7 | 0xBE | 0xBF => {
                let from = if op & 1 == 0 { Size::B } else { Size::W };
                let loc = self.modrm()?;
                let v = self.get(loc, from)?;
                let v = if op >= 0xBE { from.sext(v) } else { v };
                self.set_reg(self.reg_r(), opsize, v);
                Ok(())
            }
            0xB8 => {
                if self.i.rep != 0xF3 {
                    return Err(Exit::InvalidOpcode);
                }
                let loc = self.modrm()?;
                let v = self.get(loc, opsize)?;
                self.set_reg(self.reg_r(), opsize, v.count_ones() as u64);
                self.set_arith(if v == 0 { ZF } else { 0 });
                Ok(())
            }
            // bsf, bsr (also with F3: tzcnt and lzcnt are not reported).
            0xBC | 0xBD => {
                let loc = self.modrm()?;
                let v = self.get(loc, opsize)?;
                if v == 0 {
                    // The destination is left as it was; CF, OF, SF, AF,
                    // PF (undefined) too. (A 32-bit one in 64-bit mode:
                    // zero-extended, as QEMU does; undefined.)
                    if self.i.long && opsize == Size::D {
                        let r = self.reg_r();
                        self.set_reg(r, Size::D, self.reg(r, Size::D));
                    }
                    self.set_flags(ZF, ZF);
                } else {
                    let index = if op == 0xBC { v.trailing_zeros() } else { 63 - v.leading_zeros() };
                    self.set_reg(self.reg_r(), opsize, index as u64);
                    self.set_flags(ZF, 0);
                }
                Ok(())
            }
            0xC0 | 0xC1 => {
                let size = if op & 1 == 0 { Size::B } else { opsize };
                let loc = self.modrm()?;
                let r = self.reg_r();
                let src = self.reg(r, size);
                let dest = self.get_rmw(loc, size)?;
                let (sum, f) = alu::add(dest, src, 0, size);
                // The sum wins when both are one register.
                self.set_reg(r, size, dest);
                self.set(loc, size, sum)?;
                self.set_arith(f);
                Ok(())
            }
            0xC7 => {
                let loc = self.modrm()?;
                match (self.reg_field(), loc) {
                    (1, Loc::Mem(at)) if opsize == Size::Q => self.cmpxchg16b(at),
                    (1, Loc::Mem(at)) => self.cmpxchg8b(at),
                    // rdrand, rdseed: not reported.
                    _ => Err(Exit::InvalidOpcode),
                }
            }
            0xC8..=0xCF => {
                let r = op & 7 | self.rex_b();
                // With a 16-bit operand the result is undefined: zero, as
                // CPUs give.
                let v = match opsize {
                    Size::W => 0,
                    Size::Q => self.reg(r, Size::Q).swap_bytes(),
                    _ => (self.reg(r, Size::D) as u32).swap_bytes() as u64,
                };
                self.set_reg(r, opsize, v);
                Ok(())
            }
            // MMX, SSE, SSE2 and the three-byte maps (#1321).
            0x10..=0x17 | 0x28..=0x2F | 0x38 | 0x3A | 0x50..=0x7F | 0xC2..=0xC6 | 0xD0..=0xFE => self.simd(op),
            _ => Err(Exit::InvalidOpcode),
        }
    }

    /// bt (A3), bts (AB), btr (B3), btc (BB) of bit `offset`. With a
    /// register offset and memory, the offset is signed and picks the
    /// operand; an immediate one is taken modulo the size. CF is the
    /// bit; OF, SF, AF, PF (undefined) and ZF are left as they were.
    fn bit_op(&mut self, kind: u8, loc: Loc, offset: u64, by_register: bool) -> Result<(), Exit> {
        let size = self.i.opsize;
        let bits = size.bits() as u64;
        let (loc, bit) = match loc {
            Loc::Mem(at) if by_register => {
                let signed = size.sext(offset) as i64;
                let step = signed.div_euclid(bits as i64) * size.bytes() as i64;
                // The effective address moves, within the address size;
                // then the segment's base.
                let ea = self.i.ea;
                let moved = ea.wrapping_add(step as u64) & self.i.addrsize.mask();
                let base = at.wrapping_sub(ea);
                let at = base.wrapping_add(moved);
                // (In 64-bit mode the access checks it is canonical.)
                let at = if self.i.long { at } else { at & 0xFFFF_FFFF };
                (Loc::Mem(at), signed.rem_euclid(bits as i64) as u64)
            }
            _ => (loc, offset % bits),
        };
        let v = if kind == 0xA3 { self.get(loc, size)? } else { self.get_rmw(loc, size)? };
        let cf = (v >> bit) & 1;
        let new = match kind {
            0xAB => v | 1 << bit,
            0xB3 => v & !(1 << bit),
            0xBB => v ^ 1 << bit,
            _ => v,
        };
        if kind != 0xA3 {
            self.set(loc, size, new)?;
        }
        self.set_flags(CF, cf as u32);
        Ok(())
    }

    fn cmpxchg8b(&mut self, at: u64) -> Result<(), Exit> {
        self.check_at(at, 8)?;
        let mut b = [0u8; 8];
        self.mem.read_for_write(at, &mut b)?;
        let dest = u64::from_le_bytes(b);
        let acc = (self.cpu.gpr[reg::EDX] << 32) | (self.cpu.gpr[reg::EAX] & 0xFFFF_FFFF);
        if dest == acc {
            let new = (self.cpu.gpr[reg::ECX] << 32) | (self.cpu.gpr[reg::EBX] & 0xFFFF_FFFF);
            self.mem.write(at, &new.to_le_bytes())?;
            self.set_flags(ZF, ZF);
        } else {
            self.mem.write(at, &b)?;
            self.cpu.gpr[reg::EAX] = dest & 0xFFFF_FFFF;
            self.cpu.gpr[reg::EDX] = dest >> 32;
            self.set_flags(ZF, 0);
        }
        Ok(())
    }

    /// 0F AE: the fences and clflush here; fxsave, fxrstor, ldmxcsr,
    /// stmxcsr, xsave... go to the SIMD hook (#1321).
    fn group15(&mut self) -> Result<(), Exit> {
        let m = self.peek(0)?;
        let r = (m >> 3) & 7;
        if m >= 0xC0 {
            self.byte()?;
            // lfence, mfence, sfence; rdfsbase... are 64-bit only.
            if r < 5 || self.i.rep != 0 {
                return Err(Exit::InvalidOpcode);
            }
            // Only mfence orders more than x86's loads and stores do
            // already (a store before a later load, #1337).
            if r == 6 {
                self.mem.fence();
            }
            return Ok(());
        }
        if r == 7 && self.i.rep == 0 && !self.i.prefix66 {
            // clflush: faults as a read would.
            let at = self.modrm_mem()?;
            self.load(at, Size::B)?;
            return Ok(());
        }
        self.simd(0xAE)
    }
}
