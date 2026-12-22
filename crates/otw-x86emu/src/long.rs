//! What only 64-bit mode has (#1322): REX-extended and RIP-relative
//! addressing, canonical addresses, the operand sizes of the stack and
//! the branches, the opcodes that change meaning, `movsxd`,
//! `cmpxchg16b`, `syscall`.
//!
//! The rest of 64-bit mode is the 32-bit code with `Size::Q` and the
//! masks of [`Exec::sp_mask`] and [`Exec::next_ip`]: the prefixes read
//! REX (`decode.rs`), registers are numbered 0-15 (`reg_r`, `rex_b`).

use crate::decode::Exec;
use crate::memory::Memory;
use crate::state::{flags::*, reg, Exit, Seg, Size};

/// Whether `at` is canonical: bits 63-47 all equal (48-bit linear
/// addresses, as Windows' CPUs without 5-level paging have them).
#[inline(always)]
pub(crate) fn canonical(at: u64) -> bool {
    ((at as i64) << 16 >> 16) as u64 == at
}

/// Whether all `len` bytes (1 to 2^47) from `at` are canonical (#1335):
/// the CPUs check the whole access, so one that starts below 2^47 and
/// runs past it is `#GP`/`#SS`, one that ends at 2^47 - 1 is not. Moved
/// up by 2^47 the canonical addresses are the one range [0, 2^48) with
/// the wrap at 2^64 inside it, so one comparison does: an access that
/// wraps from the top of the upper half to 0 is canonical.
#[inline(always)]
pub(crate) fn canonical_span(at: u64, len: u64) -> bool {
    at.wrapping_add(1 << 47) <= (1 << 48) - len
}

/// The one-byte opcodes 64-bit mode does not have (`#UD`): push/pop of
/// ES, CS, SS, DS; the BCD adjustments; pusha, popa; bound (EVEX
/// there: no AVX-512); 82 (80's alias); far call and jump direct; les,
/// lds (VEX there: no AVX); into; salc. (40-4F are REX, 63 is movsxd.)
#[inline(always)]
pub(crate) fn invalid_in_long(op: u8) -> bool {
    matches!(
        op,
        0x06 | 0x07 | 0x0E | 0x16 | 0x17 | 0x1E | 0x1F | 0x27 | 0x2F | 0x37 | 0x3F | 0x60 | 0x61 | 0x62 | 0x82 | 0x9A | 0xC4 | 0xC5 | 0xCE | 0xD4 | 0xD5 | 0xD6 | 0xEA
    )
}

impl<M: Memory> Exec<'_, M> {
    /// The effective address of a memory ModRM `m` in 64-bit mode: REX.B
    /// and REX.X extend base and index, `mod 00 r/m 101` is RIP-relative
    /// (to the next instruction's address), displacements are
    /// sign-extended, a 67 prefix cuts the address to 32 bits. The
    /// default segment is SS for a base of RSP or RBP (not R12, R13).
    pub(crate) fn effective64(&mut self, m: u8) -> Result<(u64, Seg), Exit> {
        let mode = m >> 6;
        let rm = m & 7;
        let rex = self.i.rex;
        let amask = self.i.addrsize.mask();
        let mut seg = Seg::Ds;
        let mut ea: u64;
        if rm == 4 {
            let sib = self.byte()?;
            let base = ((sib & 7) | (rex & 1) << 3) as usize;
            let index = (((sib >> 3) & 7) | (rex & 2) << 2) as usize;
            ea = if sib & 7 == 5 && mode == 0 {
                Size::D.sext(self.imm32()?)
            } else {
                if base == reg::ESP || base == reg::EBP {
                    seg = Seg::Ss;
                }
                self.cpu.gpr[base]
            };
            if index != reg::ESP {
                ea = ea.wrapping_add(self.cpu.gpr[index] << (sib >> 6));
            }
        } else if rm == 5 && mode == 0 {
            let disp = Size::D.sext(self.imm32()?);
            let next = self.next_ip().wrapping_add(self.imm_after_modrm());
            return Ok((next.wrapping_add(disp) & amask, Seg::Ds));
        } else {
            let r = (rm | (rex & 1) << 3) as usize;
            if r == reg::EBP {
                seg = Seg::Ss;
            }
            ea = self.cpu.gpr[r];
        }
        match mode {
            1 => ea = ea.wrapping_add(self.imm8s(Size::Q)?),
            2 => ea = ea.wrapping_add(Size::D.sext(self.imm32()?)),
            _ => {}
        }
        Ok((ea & amask, seg))
    }

    /// How many immediate bytes follow the ModRM operand of the opcode
    /// being decoded: RIP-relative addresses count from the end of the
    /// instruction. (The SSE ones with an imm8 included: 0F 3A xx, pshufw/
    /// pshufd, the shift groups, cmpps, pinsrw, pextrw, shufps.)
    fn imm_after_modrm(&self) -> u64 {
        let r = (self.i.modrm >> 3) & 7;
        let z = if self.i.opsize == Size::W { 2 } else { 4 };
        if self.i.map0f {
            match self.i.op {
                0x3A | 0x70..=0x73 | 0xA4 | 0xAC | 0xBA | 0xC2 | 0xC4..=0xC6 => 1,
                _ => 0,
            }
        } else {
            match self.i.op {
                0x6B | 0x80 | 0x82 | 0x83 | 0xC0 | 0xC1 | 0xC6 => 1,
                0x69 | 0x81 | 0xC7 => z,
                0xF6 if r < 2 => 1,
                0xF7 if r < 2 => z,
                _ => 0,
            }
        }
    }

    /// The operand size of push, pop, pushf, popf, enter, leave, ret and
    /// the segment pushes: 64 bits in 64-bit mode (16 with a 66 prefix and
    /// no REX.W), else the operand size.
    #[inline(always)]
    pub(crate) fn stack_size(&self) -> Size {
        match self.i.opsize {
            Size::W => Size::W,
            _ if self.i.long => Size::Q,
            size => size,
        }
    }

    /// The operand size of near calls and jumps: 64 bits in 64-bit mode
    /// whatever the prefixes (Intel's CPUs ignore 66 there).
    #[inline(always)]
    pub(crate) fn branch_size(&self) -> Size {
        if self.i.long {
            Size::Q
        } else {
            self.i.opsize
        }
    }

    /// The size of a near branch's displacement (not rel8): 32 bits in
    /// 64-bit mode.
    #[inline(always)]
    pub(crate) fn rel_size(&self) -> Size {
        if self.i.long {
            Size::D
        } else {
            self.i.opsize
        }
    }

    /// A 64-bit immediate (`mov r64, imm64`, the `movabs` offsets).
    pub(crate) fn imm64(&mut self) -> Result<u64, Exit> {
        let lo = self.imm32()?;
        Ok(lo | self.imm32()? << 32)
    }

    /// 63 in 64-bit mode: `movsxd`. With REX.W the doubleword is
    /// sign-extended; without, it is a plain 32-bit (66: 16-bit) move.
    pub(crate) fn movsxd(&mut self) -> Result<(), Exit> {
        let size = self.i.opsize;
        let loc = self.modrm()?;
        let from = if size == Size::Q { Size::D } else { size };
        let v = self.get(loc, from)?;
        self.set_reg(self.reg_r(), size, from.sext(v));
        Ok(())
    }

    /// `cmpxchg16b` (0F C7 /1 with REX.W): RDX:RAX against the 16 bytes
    /// at `at` (16-byte aligned, else `#GP`); RCX:RBX in if equal, else
    /// the bytes into RDX:RAX (and written back as they were).
    pub(crate) fn cmpxchg16b(&mut self, at: u64) -> Result<(), Exit> {
        self.check_at(at, 16)?;
        if at & 15 != 0 {
            return Err(Exit::GeneralProtection);
        }
        let mut b = [0u8; 16];
        self.mem.read_for_write(at, &mut b)?;
        let dest = u128::from_le_bytes(b);
        let g = &self.cpu.gpr;
        let acc = (g[reg::EDX] as u128) << 64 | g[reg::EAX] as u128;
        if dest == acc {
            let new = (g[reg::ECX] as u128) << 64 | g[reg::EBX] as u128;
            self.mem.write(at, &new.to_le_bytes())?;
            self.set_flags(ZF, ZF);
        } else {
            self.mem.write(at, &b)?;
            self.cpu.gpr[reg::EAX] = dest as u64;
            self.cpu.gpr[reg::EDX] = (dest >> 64) as u64;
            self.set_flags(ZF, 0);
        }
        Ok(())
    }

    /// `syscall` (0F 05): RCX = the next RIP, R11 = RFLAGS, then the
    /// kernel's turn ([`Exit::Syscall`], RIP after the instruction).
    pub(crate) fn syscall(&mut self) -> Result<(), Exit> {
        let next = self.next_ip();
        self.cpu.gpr[reg::ECX] = next;
        self.cpu.gpr[reg::R11] = (self.cpu.eflags & !RF) as u64;
        self.cpu.rip = next;
        Err(Exit::Syscall)
    }
}
