//! x87, MMX, SSE and SSE2 (#1321): their state and their opcodes.
//!
//! The decoder sends `D8`-`DF` to [`x87`](Exec::x87), `9B` to
//! [`fwait`](Exec::fwait), and the two-byte MMX/SSE opcodes (with their
//! mandatory prefix in the decoded prefixes) to [`simd`](Exec::simd).
//!
//! - `softfloat`: IEEE arithmetic in software (no host floating point):
//!   the four rounding modes, x87 precision control, exception flags.
//! - `wide`: 128-bit arithmetic for the x87's transcendental instructions.
//! - `x87`, `x87_more`: the register stack, the status, control and tag
//!   words, every x87 instruction, the environment and `fnsave` images.
//! - `sse`, `sse_float`, `simd_int`: MMX, SSE and SSE2.
//!
//! # Exceptions
//!
//! Masked exceptions set their flags and give the default result.
//! Unmasked x87 exceptions set ES and B; the next waiting x87 or MMX
//! instruction (or `fwait`) is [`Exit::FloatingPoint`] (`#MF`), at that
//! instruction. An unmasked SSE exception is [`Exit::SimdFloatingPoint`]
//! (`#XM`), precise: the instruction does not write its destination,
//! MXCSR has the flags, EIP is at it.

mod simd_int;
pub(crate) mod softfloat;
mod sse;
mod sse_float;
mod wide;
mod x87;
mod x87_more;

use crate::decode::Exec;
use crate::memory::Memory;
use crate::state::Exit;
pub use softfloat::X80;
#[cfg(test)]
pub(crate) use x87::x80_of as x87_value;

/// FSW bits.
pub mod fsw {
    /// Stack fault (with IE).
    pub const SF: u16 = 0x40;
    /// Exception summary: an unmasked exception is pending.
    pub const ES: u16 = 0x80;
    pub const C0: u16 = 0x100;
    pub const C1: u16 = 0x200;
    pub const C2: u16 = 0x400;
    pub const TOP: u16 = 0x3800;
    pub const C3: u16 = 0x4000;
    /// Busy: a copy of ES.
    pub const B: u16 = 0x8000;
    pub const CC: u16 = C0 | C1 | C2 | C3;
}

/// The x87 FPU (and the MMX registers in its significands).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fpu {
    /// The physical registers R0-R7 (MM0-MM7 are their significands).
    pub regs: [X80; 8],
    /// TOP: ST(i) is `regs[(top + i) & 7]`.
    pub top: u8,
    /// The status word but TOP (its bits read as zero here).
    pub sw: u16,
    pub cw: u16,
    /// Which physical registers are not empty (bit i for R`i`): the tag
    /// word's empty or not; the rest of the tags follows the contents.
    pub valid: u8,
    /// The last non-control instruction: its opcode (11 bits), address
    /// and selector, and its memory operand's (offsets of 64 bits in
    /// 64-bit mode: `fxsave64` stores them whole, the other images their
    /// low 32 bits).
    pub fop: u16,
    pub fip: u64,
    pub fcs: u16,
    pub fdp: u64,
    pub fds: u16,
}

impl Default for Fpu {
    /// As after `fninit`.
    fn default() -> Self {
        Fpu { regs: [X80::ZERO; 8], top: 0, sw: 0, cw: 0x037F, valid: 0, fop: 0, fip: 0, fcs: 0, fdp: 0, fds: 0 }
    }
}

impl Fpu {
    /// FSW with TOP.
    pub fn status(&self) -> u16 {
        (self.sw & !fsw::TOP) | (self.top as u16) << 11
    }

    /// Sets FSW (and TOP from it).
    pub fn set_status(&mut self, v: u16) {
        self.top = ((v >> 11) & 7) as u8;
        self.sw = v & !fsw::TOP;
    }

    /// The full tag word: 00 valid, 01 zero, 10 special (NaN, infinity,
    /// denormal, unsupported), 11 empty; R0 in bits 0-1.
    pub fn tag_word(&self) -> u16 {
        let mut tw = 0u16;
        for i in 0..8 {
            let r = self.regs[i];
            let tag = if self.valid & (1 << i) == 0 {
                3
            } else if r.exp() == 0 && r.sig == 0 {
                1
            } else if r.exp() == 0 || r.exp() == 0x7FFF || r.sig >> 63 == 0 {
                2
            } else {
                0
            };
            tw |= tag << (2 * i);
        }
        tw
    }

    /// Takes a full tag word's empty tags (the others follow the contents).
    pub fn set_tag_word(&mut self, tw: u16) {
        self.valid = 0;
        for i in 0..8 {
            if (tw >> (2 * i)) & 3 != 3 {
                self.valid |= 1 << i;
            }
        }
    }

    /// ST(i).
    #[inline(always)]
    pub fn st(&self, i: u8) -> X80 {
        self.regs[self.phys(i)]
    }

    #[inline(always)]
    pub fn phys(&self, i: u8) -> usize {
        ((self.top + i) & 7) as usize
    }

    /// Whether ST(i) is empty.
    #[inline(always)]
    pub fn empty(&self, i: u8) -> bool {
        self.valid & (1 << self.phys(i)) == 0
    }

    /// MMX register `i`: R`i`'s significand.
    #[inline(always)]
    pub fn mm(&self, i: u8) -> u64 {
        self.regs[(i & 7) as usize].sig
    }

    /// Writes MMX register `i` (its exponent and sign become all ones).
    #[inline(always)]
    pub fn set_mm(&mut self, i: u8, v: u64) {
        self.regs[(i & 7) as usize] = X80::new(0xFFFF, v);
    }
}

/// MXCSR bits.
pub mod mxcsr {
    /// Denormals are zeros.
    pub const DAZ: u32 = 0x40;
    /// The exception masks (bits 7-12).
    pub const MASKS: u32 = 0x1F80;
    pub const RC: u32 = 0x6000;
    /// Flush to zero.
    pub const FZ: u32 = 0x8000;
    /// The bits that may be set (MXCSR_MASK): others are `#GP`.
    pub const WRITABLE: u32 = 0xFFFF;
    pub const DEFAULT: u32 = 0x1F80;
}

/// The x87, MMX and SSE registers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extended {
    pub fpu: Fpu,
    /// XMM0-XMM15 (XMM8-15 for 64-bit mode, #1322), lane 0 in the low bits.
    pub xmm: [u128; 16],
    pub mxcsr: u32,
}

impl Default for Extended {
    fn default() -> Self {
        Extended { fpu: Fpu::default(), xmm: [0; 16], mxcsr: mxcsr::DEFAULT }
    }
}

impl<M: Memory> Exec<'_, M> {
    /// `9B`: `#MF` if an unmasked x87 exception is pending.
    pub(crate) fn fwait(&mut self) -> Result<(), Exit> {
        if self.cpu.ext.fpu.sw & fsw::ES != 0 {
            return Err(Exit::FloatingPoint);
        }
        Ok(())
    }

    /// The ModRM `reg` field as an XMM or general register number (with
    /// REX.R in 64-bit mode, #1322). x87, MMX and `/n` groups use
    /// `reg_field` (3 bits).
    #[inline(always)]
    pub(crate) fn modrm_reg(&self) -> u8 {
        self.reg_r()
    }

    /// The memory accesses of x87/SSE operands at ModRM addresses that
    /// are not one `load`/`store` (images, m80, m128, masked moves): the
    /// one place for checks on such addresses (#1322's canonical check).
    #[inline(always)]
    pub(crate) fn ext_read(&mut self, at: u64, buf: &mut [u8]) -> Result<(), Exit> {
        self.check_at(at)?;
        self.mem.read(at, buf)?;
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn ext_read_for_write(&mut self, at: u64, buf: &mut [u8]) -> Result<(), Exit> {
        self.check_at(at)?;
        self.mem.read_for_write(at, buf)?;
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn ext_write(&mut self, at: u64, data: &[u8]) -> Result<(), Exit> {
        self.check_at(at)?;
        self.mem.write(at, data)?;
        Ok(())
    }

    /// The general register size of an SSE operand that is one: 32 bits,
    /// 64 with REX.W (#1322).
    #[inline(always)]
    pub(crate) fn gpr_size(&self) -> crate::state::Size {
        if self.i.opsize == crate::state::Size::Q {
            crate::state::Size::Q
        } else {
            crate::state::Size::D
        }
    }
}
