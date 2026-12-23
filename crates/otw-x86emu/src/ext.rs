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
//! - `sse3`, `map38`, `map3a`, `sse42`: SSE3, SSSE3, SSE4.1 and SSE4.2
//!   (#1330): the `0F 38` and `0F 3A` maps, the string compares and
//!   CRC-32C.
//!
//! # Exceptions
//!
//! Masked exceptions set their flags and give the default result.
//! Unmasked x87 exceptions set ES and B; the next waiting x87 or MMX
//! instruction (or `fwait`) is [`Exit::FloatingPoint`] (`#MF`), at that
//! instruction. An unmasked SSE exception is [`Exit::SimdFloatingPoint`]
//! (`#XM`), precise: the instruction does not write its destination,
//! MXCSR has the flags, EIP is at it.

mod map38;
mod map3a;
mod simd_int;
pub(crate) mod softfloat;
mod sse;
mod sse3;
mod sse42;
mod sse_float;
mod wide;
mod x87;
mod x87_more;

use crate::decode::Exec;
use crate::long::canonical;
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

    /// The x87 part of an FXSAVE image in its 32-bit form (its first 160
    /// bytes: FCW, FSW, the abridged tags, FOP, FIP, FCS, FDP, FDS, then
    /// ST0-ST7 in 16-byte slots; MXCSR's bytes 0), as a thread's context
    /// holds it (#1106).
    pub fn legacy_image(&self) -> [u8; 160] {
        let mut b = [0u8; 160];
        b[0..2].copy_from_slice(&self.cw.to_le_bytes());
        b[2..4].copy_from_slice(&self.status().to_le_bytes());
        b[4] = self.valid;
        b[6..8].copy_from_slice(&(self.fop & 0x7FF).to_le_bytes());
        b[8..12].copy_from_slice(&(self.fip as u32).to_le_bytes());
        b[12..14].copy_from_slice(&self.fcs.to_le_bytes());
        b[16..20].copy_from_slice(&(self.fdp as u32).to_le_bytes());
        b[20..22].copy_from_slice(&self.fds.to_le_bytes());
        for i in 0..8u8 {
            let o = 32 + 16 * i as usize;
            b[o..o + 10].copy_from_slice(&self.st(i).to_bytes());
        }
        b
    }

    /// The x87 registers from [`Fpu::legacy_image`]'s form, as `fxrstor`
    /// takes them.
    pub fn set_legacy_image(&mut self, b: &[u8; 160]) {
        let w = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
        let d = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        self.cw = w(0);
        self.set_status(w(2));
        self.valid = b[4];
        self.fop = w(6) & 0x7FF;
        self.fip = d(8) as u64;
        self.fcs = w(12);
        self.fdp = d(16) as u64;
        self.fds = w(20);
        for i in 0..8u8 {
            let o = 32 + 16 * i as usize;
            let p = self.phys(i);
            self.regs[p] = X80::from_bytes(&b[o..o + 10]);
        }
        self.summarize();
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
    /// one place for checks on such addresses (#1322's canonical check,
    /// of every byte of the image: #1335).
    #[inline(always)]
    pub(crate) fn ext_read(&mut self, at: u64, buf: &mut [u8]) -> Result<(), Exit> {
        self.check_at(at, buf.len())?;
        self.mem.read(at, buf)?;
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn ext_read_for_write(&mut self, at: u64, buf: &mut [u8]) -> Result<(), Exit> {
        self.check_at(at, buf.len())?;
        self.mem.read_for_write(at, buf)?;
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn ext_write(&mut self, at: u64, data: &[u8]) -> Result<(), Exit> {
        self.check_at(at, data.len())?;
        self.mem.write(at, data)?;
        Ok(())
    }

    /// The x87's m80 operands and its environment and save images are
    /// accessed in pieces, each checked for canonical on its own (#1335,
    /// measured on Windows x64): an m80 as its 8-byte
    /// significand then its 2-byte exponent; an image as the
    /// environment's fields (`field` bytes each, `env` bytes of them: 2
    /// of the 14-byte image, 4 of the 28-byte one, so `env / 7`),
    /// then each register's 10 bytes as an m80. So an operand that runs
    /// past the end of the canonical lower half faults in its first piece
    /// that does: a page fault in an earlier one comes first (on Windows
    /// the page below that end is never mapped: `fld tbyte` at 2^47 - 8,
    /// `fnstenv` at 2^47 - 4 page-fault there, at 2^47 - 4 and - 2 they
    /// are `#GP`). `Err` holds how many bytes come before that piece and
    /// the fault; fxsave/fxrstor and the SSE operands are checked whole.
    fn x87_pieces(&self, at: u64, len: usize, env: usize, field: usize) -> Result<(), (usize, Exit)> {
        let Err(fault) = self.check_at(at, len) else { return Ok(()) };
        // Not all canonical: `at` is (the first non-canonical byte at
        // `c`, 2^47) or nothing is accessed.
        let c = if canonical(at) { (1u64 << 47).wrapping_sub(at) as usize } else { 0 };
        let before = if c < env {
            c - c % field
        } else {
            let r = (c - env) % 10;
            c - r + if r >= 8 { 8 } else { 0 }
        };
        Err((before, fault))
    }

    /// Reads an x87 m80 or image ([`Exec::x87_pieces`]).
    pub(crate) fn x87_read(&mut self, at: u64, buf: &mut [u8], env: usize, field: usize) -> Result<(), Exit> {
        if let Err((before, fault)) = self.x87_pieces(at, buf.len(), env, field) {
            if before > 0 {
                self.mem.read(at, &mut buf[..before])?;
            }
            return Err(fault);
        }
        self.mem.read(at, buf)?;
        Ok(())
    }

    /// Writes an x87 m80 or image ([`Exec::x87_pieces`]). The pieces
    /// before a faulting one keep their bytes (a fault leaves memory as
    /// it was): their page fault comes from writing back what they hold.
    pub(crate) fn x87_write(&mut self, at: u64, data: &[u8], env: usize, field: usize) -> Result<(), Exit> {
        if let Err((before, fault)) = self.x87_pieces(at, data.len(), env, field) {
            if before > 0 {
                let mut probe = [0u8; 108];
                self.mem.read_for_write(at, &mut probe[..before])?;
                self.mem.write(at, &probe[..before])?;
            }
            return Err(fault);
        }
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
